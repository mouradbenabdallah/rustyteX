// The window itself: colors, panels, messages and the list of problems.

use super::*;

#[test]
fn focus_mode_hides_the_panels() {
    let (dir, mut ui) = open_app("focus");
    ui.key_press(Key::F11);
    ui.run_steps(60);
    assert!(ui.query_by_label("Files").is_none() && ui.query_by_label("Recompile").is_none());
    ui.key_press(Key::Escape);
    ui.run_steps(60);
    assert!(ui.query_by_label("Files").is_some() && ui.query_by_label("Recompile").is_some());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn app_rests_when_nothing_happens() {
    let (dir, mut ui) = open_app("idle");
    let delay = |ui: &Harness<App>| ui.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let settle = |ui: &mut Harness<App>| {
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(60));
            ui.run_steps(10);
        }
    };
    let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 5];
    ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
    ui.state_mut().show_thumbs = true;
    settle(&mut ui);
    assert!(delay(&ui) > Duration::from_millis(50), "{:?}", ui.ctx.repaint_causes());

    ui.state_mut().pdf.as_mut().unwrap().go_to_page(2);
    settle(&mut ui);
    ui.key_press(Key::F5);
    ui.run_steps(3);
    settle(&mut ui);
    assert!(delay(&ui) > Duration::from_millis(50), "{:?}", ui.ctx.repaint_causes());
    ui.key_press(Key::Escape);
    settle(&mut ui);
    assert_eq!(ui.state().pdf.as_ref().unwrap().page, 2, "it should start and end on the page being read");
    assert!(delay(&ui) > Duration::from_millis(50), "{:?}", ui.ctx.repaint_causes());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_window_that_cannot_open_is_explained() {
    let text = no_window(Some(&eframe::Error::AppCreation("no OpenGL { a: 1 }".into())));
    assert!(text.contains("Update the driver of your graphics card") && text.ends_with("no OpenGL)"), "{text}");
    assert!(no_window(None).contains("Install the newest version"));
}

#[test]
fn app_starts_on_the_welcome_page() {
    let cfg = Config { check_updates: false, last_project: Some(std::env::temp_dir()), ..Default::default() };
    assert!(App::new(&egui::Context::default(), cfg, None).project.is_none());
}

#[test]
fn update_banner_can_be_dismissed() {
    let (dir, mut ui) = open_app("update");
    ui.state_mut().update = Some("9.9.9".into());
    ui.state_mut().show_update = true;
    ui.run_steps(40);
    assert!(ui.query_by_label("rustyteX 9.9.9 is available").is_some());
    ui.get_by_label("Later").click();
    ui.run_steps(60);
    assert!(ui.query_by_label("rustyteX 9.9.9 is available").is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn theme_switch_changes_colors_gradually() {
    let (dir, mut ui) = open_app("theme");
    ui.get_by_label("Dark theme").click();
    ui.run_steps(4);
    let halfway = ui.state().darkness;
    assert!(!ui.state().cfg.dark);
    assert!(halfway > 0.0 && halfway < 1.0, "{halfway}");
    ui.run_steps(60);
    assert_eq!(ui.state().darkness, 0.0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn clicking_a_problem_moves_the_cursor_to_its_line() {
    let (dir, mut ui) = open_app("problem");
    ui.state_mut().errors = vec![crate::help::Problem { place: Some(("main.tex".into(), 3)), .."Something is wrong".into() }];
    ui.state_mut().show_log = true;
    ui.run_steps(60);
    ui.get_by_label("Something is wrong").click();
    ui.run_steps(10);
    assert_eq!(ui.state().cursor, (3, 1));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_problem_is_repaired_with_one_click() {
    let (dir, mut ui) = open_app("repair");
    let change =
        |file: &str, old: &str, new: &str| crate::help::Change::Line { file: file.into(), line: 1, old: old.into(), new: new.into() };
    let fix = |label: &str, change| Some(crate::help::Fix { label: label.into(), change });
    let problems = [
        crate::help::Problem { fix: fix("Repair two", change("main.tex", "two", "deux")), .."Here".into() },
        crate::help::Problem { fix: fix("Repair hello", change("parts/intro.tex", "Hello", "Salut")), .."Elsewhere".into() },
    ];
    ui.state_mut().errors = problems.to_vec();
    ui.state_mut().show_log = true;
    ui.run_steps(30);
    ui.get_by_label("Repair two").click();
    ui.run_steps(3);
    assert_eq!(buffer(&ui), "one\ndeux\nthree\nfour\n");
    ui.state_mut().errors = problems.to_vec();
    ui.state_mut().show_log = true;
    ui.run_steps(30);
    ui.get_by_label("Repair hello").click();
    ui.run_steps(3);
    assert_eq!(fs::read_to_string(dir.join("parts/intro.tex")).unwrap(), "Salut\n");
    ui.state_mut().errors = problems.to_vec();
    ui.run_steps(5);
    ui.get_by_label("This does not help? Report a problem").click();
    ui.run_steps(5);
    assert!(matches!(&ui.state().dialog, Dialog::Report(text) if text.contains("rustyteX") && !text.contains(&*dir.to_string_lossy())));
    ui.get_by_label("Cancel").click();
    ui.run_steps(3);
    assert!(matches!(ui.state().dialog, Dialog::None));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn offers_to_install_a_missing_package() {
    let (dir, mut ui) = open_document("package", "Hello");
    let texbin = dir.join("tex");
    fs::create_dir_all(&texbin).unwrap();
    ui.state_mut().texbin = Some(texbin.clone());
    ui.state_mut().packages.look("! LaTeX Error: File `lettrine.sty' not found.");
    ui.state_mut().show_log = true;
    ui.state_mut().bottom_tab = BottomTab::Problems;
    ui.run_steps(30);
    ui.get_by_label("This document needs lettrine");
    if !packages::has_dnf() {
        // Without a package manager there is nothing to click.
        assert!(ui.query_by_role_and_label(Role::Button, "Install").is_none());
    }
    // A package manager that always fails: the reason is shown and can be tried again.
    let tlmgr = if cfg!(windows) {
        ("tlmgr.bat", "@echo No connection\r\n@exit /b 1\r\n")
    } else {
        ("tlmgr", "#!/bin/sh\necho No connection\nexit 1\n")
    };
    fs::write(texbin.join(tlmgr.0), tlmgr.1).unwrap();
    #[cfg(unix)]
    fs::set_permissions(texbin.join(tlmgr.0), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    ui.run_steps(2);
    ui.get_by_role_and_label(Role::Button, "Install").click();
    let started = Instant::now();
    while ui.query_by_label("No connection").is_none() && started.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(20));
        ui.run_steps(1);
    }
    ui.get_by_label("No connection");
    ui.get_by_role_and_label(Role::Button, "Try again");
    // Once the document compiles, the message is gone.
    ui.state_mut().packages.look("Output written on main.pdf");
    ui.run_steps(2);
    assert!(ui.query_by_label("This document needs lettrine").is_none());
    let _ = fs::remove_dir_all(dir);
}
