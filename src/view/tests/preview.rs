// The PDF next to the text: scrolling, zoom, and what happens after compiling.

use super::*;

#[test]
fn mouse_wheel_scrolls_through_all_pages() {
    let (dir, mut ui) = open_app("wheel");
    let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 5];
    ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
    ui.run_steps(5);
    let mut seen = vec![0];
    for _ in 0..200 {
        ui.event(egui::Event::PointerMoved(pos2(1000.0, 400.0)));
        ui.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, -1.0),
            source: egui::MouseWheelSource::Unknown,
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
        ui.run_steps(3);
        let page = ui.state().pdf.as_ref().unwrap().page;
        if seen.last() != Some(&page) {
            seen.push(page);
        }
    }
    assert_eq!(seen, [0, 1, 2, 3, 4]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn the_pdf_stays_at_its_place_after_compiling() {
    let (dir, mut ui) = open_app("place");
    let compiled = |ui: &mut Harness<App>, texts: &str| {
        let texts: Vec<&str> = texts.split(' ').collect();
        let document = crate::pdf::Document::open(crate::pdf::tests::sample(&texts, "ABCDEF")).unwrap();
        let result = CompileResult { ok: true, status: 0, passes: 1, log: String::new(), pdf: None, sync: None, elapsed_ms: 900 };
        let (send, receive) = mpsc::channel();
        ui.state_mut().compile_rx = Some(receive);
        send.send(News::Done(Box::new((result, Vec::new(), Some(Ok(document)))))).unwrap();
        ui.run_steps(8);
    };
    let place = |ui: &Harness<App>| ui.state().pdf.as_ref().map(|pdf| (pdf.page, pdf.offset.y.round())).unwrap();
    compiled(&mut ui, "a b c d e f g h i");
    assert_eq!(place(&ui), (0, 0.0));
    for _ in 0..20 {
        ui.event(egui::Event::PointerMoved(pos2(1000.0, 400.0)));
        ui.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, -1.0),
            source: egui::MouseWheelSource::Unknown,
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
        ui.run_steps(3);
    }
    ui.run_steps(30);
    let before = place(&ui);
    assert!(before.0 > 0, "{before:?}");
    for texts in ["a b c d e f g h i", "a X c Y e f g h i", "a X c Y e f g h i j k"] {
        compiled(&mut ui, texts);
        assert_eq!(place(&ui), before, "{texts}");
    }
    // A document that is shorter now shows its end.
    compiled(&mut ui, "a");
    assert_eq!(place(&ui).0, 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn page_buttons_glide_through_the_document() {
    let (dir, mut ui) = open_app("pages");
    let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 5];
    ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
    ui.run_steps(5);
    ui.get_by_label("Next page").click();
    ui.run_steps(3);
    std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
    ui.run_steps(5);
    assert_eq!(ui.state().pdf.as_ref().unwrap().page, 1);
    ui.get_by_label("Next page").click();
    ui.run_steps(3);
    let gliding = ui.state().pdf.as_ref().unwrap().glide.is_some();
    assert!(gliding, "the page should move smoothly");
    std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
    ui.run_steps(5);
    let pdf = ui.state().pdf.as_ref().unwrap();
    assert_eq!(pdf.page, 2);
    assert!(pdf.glide.is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn presentation_turns_pages_and_returns() {
    let (dir, mut ui) = open_app("present");
    let pages = vec![PageInfo { width: 400.0, height: 300.0 }; 3];
    ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
    ui.run_steps(3);
    ui.key_press(Key::F5);
    ui.run_steps(3);
    assert!(ui.query_by_label("Presentation").is_some() && ui.query_by_label("Files").is_none());
    for _ in 0..5 {
        ui.key_press(Key::Space);
        ui.run_steps(2);
    }
    ui.key_press(Key::Escape);
    ui.run_steps(3);
    std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
    ui.run_steps(5);
    assert!(ui.query_by_label("Files").is_some());
    assert_eq!(ui.state().pdf.as_ref().unwrap().page, 2);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn pinch_zoom_keeps_the_point_under_the_pointer() {
    let (dir, mut ui) = open_app("zoom");
    let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 5];
    ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
    ui.run_steps(5);
    ui.state_mut().pdf.as_mut().unwrap().go_to_page(2);
    ui.run_steps(2);
    std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
    ui.run_steps(5);
    let at = pos2(1000.0, 400.0);
    let point = |ui: &Harness<App>| {
        let pdf = ui.state().pdf.as_ref().unwrap();
        let page = ui.get_by_label("Page 3").rect();
        ((at - page.min) / pdf.last_scale, pdf.last_scale)
    };
    let (before, old_scale) = point(&ui);
    ui.event(Event::PointerMoved(at));
    ui.event(Event::Zoom(1.5));
    ui.run_steps(60);
    let (after, scale) = point(&ui);
    assert!((scale / old_scale - 1.5).abs() < 0.02, "{old_scale} -> {scale}");
    assert!((after - before).length() < 2.0, "{before:?} -> {after:?}");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn live_preview_compiles_and_links_code_with_pdf() {
    if find_texbin().is_none() {
        return;
    }
    let (dir, mut ui) = open_app("live");
    let wait = |ui: &mut Harness<App>, done: &dyn Fn(&App) -> bool| {
        let start = Instant::now();
        while !done(ui.state()) && start.elapsed() < Duration::from_secs(90) {
            std::thread::sleep(Duration::from_millis(20));
            ui.run_steps(1);
        }
        assert!(done(ui.state()), "timed out: {:?}", ui.state().errors);
    };
    fs::write(dir.join("parts/intro.tex"), "\n\nText from the other file.\n").unwrap();
    ui.state_mut().cfg.live_preview = true;
    let source =
        "\\documentclass{article}\n\\begin{document}\nFirst line.\n\n\\input{parts/intro}\n\\newpage\nLast page.\n\\end{document}\n";
    write(&mut ui, source);
    wait(&mut ui, &|app| app.pdf.is_some());
    assert_eq!(ui.state().pdf.as_ref().unwrap().pages.len(), 2);

    // From the code to the PDF.
    ui.state_mut().goto = Some(editor::Goto::Line(7));
    ui.run_steps(3);
    ui.key_press_modifiers(Modifiers::COMMAND, Key::J);
    ui.run_steps(2);
    let (page, area, _) = ui.state().pdf.as_ref().unwrap().flash.unwrap();
    assert_eq!(page, 1);

    // And back, by double-clicking the same place.
    ui.state_mut().goto = Some(editor::Goto::Line(1));
    std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
    ui.run_steps(5);
    let scale = ui.state().pdf.as_ref().unwrap().last_scale;
    let at = ui.get_by_label("Page 2").rect().min + vec2(area.left + 30.0, (area.top + area.bottom) / 2.0) * scale;
    ui.event(Event::PointerMoved(at));
    for pressed in [true, false, true, false] {
        ui.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        ui.run_steps(1);
    }
    ui.run_steps(4);
    assert_eq!(ui.state().cursor.0, 7);

    // A mistake keeps the last good PDF and does not open the problem list.
    write(&mut ui, &source.replace("First", "\\firrst"));
    wait(&mut ui, &|app| !app.errors.is_empty());
    assert!(ui.state().pdf.is_some() && !ui.state().show_log);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn outdated_compilations_are_stopped() {
    if find_texbin().is_none() {
        return;
    }
    let (dir, mut ui) = open_app("outdated");
    let wait = |ui: &mut Harness<App>, done: &dyn Fn(&App) -> bool| {
        let start = Instant::now();
        while !done(ui.state()) && start.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(20));
            ui.run_steps(1);
        }
        assert!(done(ui.state()), "timed out: {:?}", ui.state().errors);
    };
    let document = |text: &str| format!("\\documentclass{{article}}\n\\begin{{document}}\n{text}\n\\end{{document}}\n");
    let endless = document("\\def\\x{\\x}\\x");
    // While typing, the new text replaces a compilation that has just begun.
    ui.state_mut().cfg.live_preview = true;
    write(&mut ui, &endless);
    wait(&mut ui, &|app| app.compile_rx.is_some());
    ui.state_mut().compile_took = Duration::from_secs(1000);
    write(&mut ui, &document("One"));
    wait(&mut ui, &|app| app.pdf.is_some());
    // The button compiles the current text, even if it was not saved yet.
    ui.state_mut().cfg.live_preview = false;
    ui.state_mut().pdf = None;
    write(&mut ui, &endless);
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    ui.run_steps(2);
    assert!(ui.state().compile_rx.is_some());
    write(&mut ui, &document("Two"));
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    wait(&mut ui, &|app| app.pdf.is_some());
    assert!(ui.state().errors.is_empty() && !ui.state().quiet);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_chapter_is_shown_before_the_rest() {
    let (dir, mut ui) = open_app("chapter-first");
    let document = |texts: &[&str]| crate::pdf::Document::open(crate::pdf::tests::sample(texts, "ABCDEF")).unwrap();
    let (send, receive) = mpsc::channel();
    let app = ui.state_mut();
    app.compile_rx = Some(receive);
    app.quiet = true;
    app.stopped = true;
    app.compile_took = Duration::from_secs(1);
    app.compile_started = Some(Instant::now() - Duration::from_secs(5));
    assert!(!app.should_stop());
    send.send(News::Pages(document(&["old", "new"]), None, Some(Duration::from_millis(400)))).unwrap();
    ui.run_steps(2);
    let app = ui.state_mut();
    assert_eq!(app.pdf.as_ref().unwrap().pages.len(), 2);
    // Newer text does not have to wait for the rest, but the rest gets its turn in the end.
    assert!(app.compile_rx.is_some() && app.should_stop());
    app.completed = Instant::now() - COMPLETE_EVERY;
    assert!(!app.should_stop());
    // An incomplete document cannot be saved.
    app.export_pdf();
    assert!(app.toast.take().unwrap().0.contains("still being compiled"));
    let result = CompileResult { ok: true, status: 0, passes: 1, log: String::new(), pdf: None, sync: None, elapsed_ms: 3500 };
    send.send(News::Done(Box::new((result, Vec::new(), Some(Ok(document(&["old", "new", "more"]))))))).unwrap();
    ui.run_steps(2);
    let app = ui.state();
    assert_eq!((app.pdf.as_ref().unwrap().pages.len(), app.compile_msg.as_str()), (3, "Compiled in 0.4 s (all pages: 3.5 s)"));
    assert!(app.compile_rx.is_none() && app.drafted.is_none());
    // A damaged picture: the pages are there, but the user has to know. Not while writing.
    for quiet in [true, false] {
        let app = ui.state_mut();
        let (send, receive) = mpsc::channel();
        (app.compile_rx, app.quiet, app.show_log) = (Some(receive), quiet, false);
        let result = CompileResult { ok: true, status: 0, passes: 1, log: String::new(), pdf: None, sync: None, elapsed_ms: 3500 };
        let found = vec![crate::help::Problem::from("LaTeX cannot read the picture a.png")];
        send.send(News::Done(Box::new((result, found, Some(Ok(document(&["old"]))))))).unwrap();
        ui.run_steps(2);
        let app = ui.state();
        assert_eq!((app.errors.len(), app.pdf.as_ref().unwrap().pages.len(), app.show_log), (1, 1, !quiet));
    }
    let _ = fs::remove_dir_all(dir);
}
