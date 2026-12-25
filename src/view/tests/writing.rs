// Writing: suggestions, search, spelling, formulas, tables and the visual editor.

use super::*;

#[test]
fn completion_inserts_commands_and_environments() {
    let (dir, mut ui) = open_app("complete");
    write(&mut ui, "\\label{sec:first}\n");
    type_text(&mut ui, "\\beg");
    assert!(ui.query_by_label("\\begin").is_some(), "the list should be open");
    ui.key_press(Key::Enter);
    ui.run_steps(4);
    type_text(&mut ui, "itemi");
    assert_eq!(buffer(&ui), "\\label{sec:first}\n\\begin{itemi}");
    ui.key_press(Key::Tab);
    ui.run_steps(4);
    assert_eq!(buffer(&ui), "\\label{sec:first}\n\\begin{itemize}\n  \\item \n\\end{itemize}");
    type_text(&mut ui, "see \\ref");
    ui.key_press(Key::Enter);
    ui.run_steps(4);
    // The labels of the project are offered right away.
    ui.key_press(Key::Enter);
    ui.run_steps(4);
    assert!(buffer(&ui).contains("\\item see \\ref{sec:first}\n"), "{}", buffer(&ui));
    ui.key_press(Key::Enter);
    ui.run_steps(4);
    assert!(buffer(&ui).contains("{sec:first\n}") || buffer(&ui).contains("{sec:first}\n  \\item "), "Enter should work normally again");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn finds_and_replaces_in_the_file() {
    let (dir, mut ui) = open_app("find");
    write(&mut ui, "One two one two one");
    ui.key_press_modifiers(Modifiers::COMMAND, Key::H);
    ui.run_steps(20);
    type_text(&mut ui, "one");
    ui.run_steps(5);
    assert!(ui.query_by_label("1 of 3").is_some());
    ui.key_press(Key::Enter);
    ui.run_steps(5);
    assert!(ui.query_by_label("2 of 3").is_some());
    ui.state_mut().find.with = "1".into();
    ui.get_by_label("Replace").click();
    ui.run_steps(5);
    assert_eq!(buffer(&ui), "One two 1 two one");
    ui.get_by_label("Replace all").click();
    ui.run_steps(5);
    assert_eq!(buffer(&ui), "1 two 1 two 1");
    ui.key_press(Key::Escape);
    ui.run_steps(30);
    assert!(!ui.state().find.open);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn replaces_in_the_whole_project_after_asking() {
    let (dir, mut ui) = open_app("project-find");
    write(&mut ui, "Hello there");
    ui.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    ui.run_steps(20);
    type_text(&mut ui, "hello");
    ui.run_steps(30);
    assert!(ui.query_by_label("2 results in 2 files").is_some());
    ui.state_mut().find.replacing = true;
    ui.state_mut().find.with = "Bye".into();
    ui.run_steps(30);
    ui.get_by_label("Replace all").click();
    ui.run_steps(5);
    assert_eq!(fs::read_to_string(dir.join("parts/intro.tex")).unwrap(), "Hello\n", "must ask first");
    ui.get_all_by_label("Replace all").last().unwrap().click();
    ui.run_steps(5);
    assert_eq!(fs::read_to_string(dir.join("parts/intro.tex")).unwrap(), "Bye\n");
    assert_eq!(buffer(&ui), "Bye there");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn outline_and_palette_go_to_headings() {
    let (dir, mut ui) = open_app("outline");
    fs::write(dir.join("parts/intro.tex"), "text\n\\subsection{Details}\n").unwrap();
    ui.state_mut().project.as_mut().unwrap().refresh();
    write(&mut ui, "\\section{Start}\n\\input{parts/intro}\n");
    ui.run_steps(30);
    ui.get_by_label("Details").click();
    ui.run_steps(5);
    assert_eq!(ui.state().project.as_ref().unwrap().active.as_deref(), Some("parts/intro.tex"));
    assert_eq!(ui.state().cursor, (2, 1));

    ui.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    ui.run_steps(5);
    type_text(&mut ui, "start");
    ui.key_press(Key::Enter);
    ui.run_steps(5);
    assert!(ui.state().palette.is_none());
    assert_eq!(ui.state().project.as_ref().unwrap().active.as_deref(), Some("main.tex"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn spelling_marks_mistakes_and_corrects_them() {
    let (dir, mut ui) = open_app("spelling");
    ui.state_mut().cfg.spelling = Language::English;
    write(&mut ui, "The browwn fox. ");
    let start = Instant::now();
    while ui.state().misspelled.is_empty() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
        ui.run_steps(1);
    }
    assert_eq!(ui.state().misspelled.first(), Some(&(4..10)));
    let word = ui.get_by_role(Role::MultilineTextInput).rect();
    let at = pos2(word.left() + 54.0 + 6.0 * 8.4, word.top() + 20.0);
    for pressed in [true, false] {
        ui.event(Event::PointerMoved(at));
        ui.event(Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        ui.run_steps(3);
    }
    ui.get_by_label("brown").click();
    ui.run_steps(5);
    assert_eq!(buffer(&ui), "The brown fox. ");
    assert!(ui.state().misspelled.is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn toolbar_formats_the_selection() {
    let (dir, mut ui) = open_document("toolbar", "world");
    ui.get_by_label("Bold (Ctrl+B)").click();
    ui.run_steps(5);
    assert!(source(&ui).contains("Hello \\textbf{world}\n"), "{}", source(&ui));
    ui.key_press_modifiers(Modifiers::COMMAND, Key::B);
    ui.run_steps(5);
    assert_eq!(source(&ui), DOCUMENT, "the second time removes it");
    ui.key_press_modifiers(Modifiers::COMMAND, Key::I);
    ui.run_steps(5);
    ui.event(Event::Text("moon".into()));
    ui.run_steps(5);
    assert!(source(&ui).contains("Hello \\emph{moon}\n"), "typing replaces the selected word");
    ui.get_by_label("Text style").click();
    ui.run_steps(10);
    ui.get_by_label("Section").click();
    ui.run_steps(5);
    assert!(source(&ui).contains("\n\\section{Hello \\emph{moon}}\n"), "{}", source(&ui));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn symbols_are_searched_drawn_and_inserted() {
    let (dir, mut ui) = open_document("symbols", "Hello");
    ui.get_by_label("Symbols").click();
    ui.run_steps(40);
    ui.get_by_label("Search symbols").focus();
    ui.run_steps(3);
    ui.event(Event::Text("quaternions".into()));
    ui.run_steps(5);
    ui.get_by_label("\\mathbb{H}").click();
    ui.run_steps(5);
    assert!(source(&ui).contains("\\usepackage{amssymb}\n\\begin{document}\n$\\mathbb{H}$ world"), "{}", source(&ui));

    // Draw an arrow with the mouse.
    let pad = ui.get_by_label("Draw a symbol").rect();
    let at = |x: f32, y: f32| pad.min + vec2(x, y);
    for line in [[at(20.0, 70.0), at(75.0, 70.0), at(130.0, 71.0)], [at(108.0, 50.0), at(130.0, 70.0), at(108.0, 92.0)]] {
        let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        ui.event(Event::PointerMoved(line[0]));
        ui.event(button(line[0], true));
        ui.run_steps(2);
        for pos in line {
            ui.event(Event::PointerMoved(pos));
            ui.run_steps(2);
        }
        ui.event(button(line[2], false));
        ui.run_steps(2);
    }
    assert!(ui.query_by_label("\\rightarrow").is_some(), "the drawing should look like an arrow");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn spreadsheet_cells_are_pasted_into_a_table() {
    let (dir, mut ui) = open_document("table", "world");
    ui.get_by_label("Table").click();
    ui.run_steps(5);
    ui.event(Event::Paste("Name\tAge\nAda\t36\nLinus\t21\nGrace\t85\n".into()));
    ui.run_steps(5);
    ui.get_by_label("Caption").focus();
    ui.run_steps(3);
    ui.event(Event::Text("People".into()));
    ui.run_steps(3);
    ui.get_by_label("Add to document").click();
    ui.run_steps(5);
    let text = source(&ui);
    assert!(text.contains("\\usepackage{booktabs}") && text.contains("\\caption{People}"), "{text}");
    assert!(text.contains("Name & Age &  \\\\\n    \\midrule") && text.contains("Grace & 85 &"), "{text}");
    // The cursor is still in the table, so the button edits it now.
    let inside = text.find("Linus").unwrap();
    ui.state_mut().goto = Some(editor::Goto::Range(inside..inside, true));
    ui.run_steps(5);
    ui.get_by_label("Table").click();
    ui.run_steps(5);
    ui.get_by_label("Delete column 3").click();
    ui.run_steps(5);
    ui.get_by_label("Save").click();
    ui.run_steps(5);
    let text = source(&ui);
    assert!(text.contains("Grace & 85 \\\\") && text.matches("\\begin{table}").count() == 1, "{text}");
    assert_eq!(text.matches("booktabs").count(), 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn formula_preview_follows_the_cursor() {
    if find_texbin().is_none() {
        return;
    }
    let (dir, mut ui) = open_document("formula", "world");
    ui.key_press_modifiers(Modifiers::COMMAND, Key::M);
    ui.run_steps(3);
    assert!(source(&ui).contains("$world$"));
    ui.state_mut().project.as_mut().unwrap().last_edit = None;
    let started = Instant::now();
    while !ui.state().tools.has_picture() {
        ui.run_steps(2);
        let formula = ui.state_mut().tools.formula("world");
        assert!(started.elapsed() < PATIENCE, "the formula should be rendered: {formula}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn visual_editor_edits_the_same_text() {
    let (dir, mut ui) = open_document("visual", "world");
    let text = "\\documentclass{article}\n\\begin{document}\n\\section{Été}\nHello \\textbf{big} world\n\\begin{itemize}\n  \\item one\n\\end{itemize}\n\
        \\begin{tabular}{ll}\na & b \\\\\n\\end{tabular}\n\\end{document}\n";
    ui.state_mut().project.as_mut().unwrap().buffer = text.into();
    ui.state_mut().text_changed();
    ui.get_by_label("Visual editor").click();
    ui.run_steps(30);
    assert!(ui.state().cfg.visual);
    let caret = |ui: &mut Harness<App>, find: &str| {
        let text = source(ui);
        let at = text[..text.find(find).unwrap()].chars().count() + find.chars().count();
        ui.state_mut().goto = Some(editor::Goto::Range(at..at, true));
        ui.run_steps(5);
    };
    // Typing changes the source, and Enter continues the list.
    caret(&mut ui, "world");
    ui.event(Event::Text(" again".into()));
    ui.run_steps(5);
    assert!(source(&ui).contains("\\textbf{big} world again\n"));
    caret(&mut ui, "one");
    ui.key_press(Key::Enter);
    ui.run_steps(5);
    ui.event(Event::Text("two".into()));
    ui.run_steps(5);
    assert!(source(&ui).contains("  \\item one\n  \\item two\n\\end{itemize}"), "{}", source(&ui));
    // Going through the whole text with the arrow keys shows and hides markup without trouble.
    caret(&mut ui, "document");
    for _ in 0..source(&ui).chars().count() {
        ui.key_press(Key::ArrowRight);
        ui.run_steps(1);
    }
    assert_eq!(ui.state().caret, source(&ui).chars().count());
    ui.get_by_label("Visual editor").click();
    ui.run_steps(5);
    assert!(!ui.state().cfg.visual);
    let _ = fs::remove_dir_all(dir);
}

/// Typing must work at every place, also next to letters of several bytes.
#[test]
fn typing_in_formulas_keeps_the_window_open() {
    let (dir, mut ui) = open_document("typing", "world");
    // The app draws a box for letters that its fonts do not have; tests would stop.
    ui.ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
    // Without TeX there would be no preview; here only its preparation matters.
    ui.state_mut().texbin = Some(dir.clone());
    for (text, typed) in [("$x|$", "é"), ("$\\text{|}$", "é"), ("$|aé$", "x"), ("$|x$-ième", ""), ("$|abc$-ième", ""), ("$|aé$", "→")]
    {
        let at = text.find('|').unwrap();
        let start = text[..at].chars().count();
        ui.state_mut().project.as_mut().unwrap().buffer = text.replace('|', "");
        ui.state_mut().text_changed();
        ui.state_mut().goto = Some(editor::Goto::Range(start..start, true));
        ui.run_steps(5);
        if typed.is_empty() {
            for _ in 0..3 {
                ui.key_press(Key::Delete);
                ui.run_steps(1);
            }
        } else {
            ui.event(Event::Text(typed.into()));
            ui.run_steps(3);
            assert_eq!(source(&ui), text.replace('|', typed));
        }
    }
    // Random keys, in the code and the visual editor.
    let mut random = crate::random_tests::Random(3);
    for round in 0..24 {
        ui.state_mut().cfg.visual = round % 2 == 1;
        ui.state_mut().project.as_mut().unwrap().buffer = random.text(30);
        ui.state_mut().text_changed();
        for _ in 0..12 {
            let count = source(&ui).chars().count();
            let (a, b) = (random.below(count + 1), random.below(count + 1));
            let end = if random.below(2) == 0 { a } else { b };
            ui.state_mut().goto = Some(editor::Goto::Range(a.min(end)..a.max(end), true));
            ui.run_steps(2);
            match random.below(6) {
                0 => ui.key_press(Key::Backspace),
                1 => ui.key_press(Key::Enter),
                2 => ui.key_press(Key::Tab),
                3 => ui.key_press_modifiers(Modifiers::COMMAND, Key::Z),
                _ => ui.event(Event::Text(["é", "$", "\\be", "x", "→", "{", "👩‍👩‍👧"][random.below(7)].into())),
            }
            ui.run_steps(2);
        }
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn table_is_found_again_when_the_text_moved() {
    let (dir, mut ui) = open_document("moved", "world");
    let table = "\\begin{tabular}{l}\na \\\\\n\\end{tabular}";
    ui.state_mut().project.as_mut().unwrap().buffer = format!("{table}é");
    ui.state_mut().edit_table_at(0);
    ui.run_steps(3);
    ui.state_mut().project.as_mut().unwrap().buffer = format!("ééé {table}é");
    ui.get_by_label("Save").click();
    ui.run_steps(3);
    assert!(source(&ui).starts_with("ééé \\begin{tabular}{l}\n  \\toprule") && source(&ui).ends_with("\\end{tabular}é"), "{}", source(&ui));
    let _ = fs::remove_dir_all(dir);
}
