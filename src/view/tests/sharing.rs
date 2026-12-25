// Two windows that write together.

use super::*;

#[test]
fn two_windows_write_together() {
    let (dir, mut ann) = open_document("ann", "world");
    ann.state_mut().save_active();
    let wake: collab::Wake = std::sync::Arc::new(|| {});
    let files = ann.state().files_for_test();
    let session = collab::host("Demo", "Ann", files, None, wake.clone()).unwrap();
    let port = session.invitation.address.rsplit(':').next().unwrap().to_owned();
    let address = session.invitation.to_string().replacen(&session.invitation.address, &format!("127.0.0.1:{port}"), 1);
    ann.state_mut().begin_session(session, true);
    let (other, mut ben) = open_app("ben");
    let session = collab::join(collab::Invitation::parse(&address).unwrap(), "Ben", wake).unwrap();
    ben.state_mut().begin_session(session, false);

    let both = |ann: &mut Harness<App>, ben: &mut Harness<App>, done: &dyn Fn(&App, &App) -> bool, what: &str| {
        let started = Instant::now();
        while started.elapsed() < PATIENCE {
            ann.run_steps(1);
            ben.run_steps(1);
            if done(ann.state(), ben.state()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("{what}: {:?} / {:?}", source(ann), source(ben));
    };
    let text = |app: &App| app.project.as_ref().unwrap().buffer.clone();
    both(
        &mut ann,
        &mut ben,
        &|_, b| text(b) == DOCUMENT && b.project.as_ref().unwrap().root.ends_with("Demo (shared)") || text(b) == DOCUMENT,
        "opening",
    );
    let copy = ben.state().project.as_ref().unwrap().root.clone();
    assert!(copy != other && copy.join("parts/intro.tex").is_file());

    // Both type at the same time, at different places.
    let at = DOCUMENT.find("Hello").unwrap();
    ben.state_mut().goto = Some(editor::Goto::Range(at..at, true));
    ben.run_steps(5);
    ann.event(Event::Text("moon".into()));
    ben.event(Event::Text("Oh! ".into()));
    both(&mut ann, &mut ben, &|a, b| text(a).contains("Oh! Hello moon\n") && text(a) == text(b), "typing");
    // Undo takes back only what Ann wrote.
    ann.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    both(&mut ann, &mut ben, &|a, b| text(a).contains("Oh! Hello world\n") && text(a) == text(b), "undo");
    // Each sees where the other is.
    assert_eq!(ann.state().share.as_ref().unwrap().people.values().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Ben"]);
    // A picture that Ben adds appears in Ann's project, and changes in closed files are saved.
    ben.event(Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([4, 4], egui::Color32::RED))));
    both(&mut ann, &mut ben, &|a, b| dir.join("images/image-1.png").is_file() && text(a) == text(b), "picture");
    ben.state_mut().select_file("parts/intro.tex");
    ben.run_steps(3);
    ben.state_mut().project.as_mut().unwrap().buffer = "Changed by Ben\n".into();
    ben.state_mut().text_changed();
    both(&mut ann, &mut ben, &|_, _| fs::read_to_string(dir.join("parts/intro.tex")).unwrap() == "Changed by Ben\n", "closed file");
    // When Ann stops sharing, Ben keeps the copy.
    ann.state_mut().share = None;
    both(&mut ann, &mut ben, &|_, b| b.share.is_none(), "end");
    assert!(copy.join("images/image-1.png").is_file());
    for dir in [dir, other, copy] {
        let _ = fs::remove_dir_all(dir);
    }
}

/// Set RUSTYTEX_FUZZ to a number of seconds to look longer.
#[test]
fn a_malicious_host_cannot_break_the_window() {
    use collab::{any_message, Message, Session};
    let time = std::env::var("RUSTYTEX_FUZZ").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let started = Instant::now();
    let mut random: u64 = 88172645463325252;
    let mut dice = |sides: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % sides as u64) as usize
    };
    let (dir, mut ui) = open_app("malicious");
    // As in the app: a box instead of a character that no font has.
    ui.ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
    let mut copies = Vec::new();
    let mut rounds = 0;
    while started.elapsed() < Duration::from_secs(time) || rounds == 0 {
        rounds += 1;
        let (session, host, sent) = Session::for_test();
        ui.state_mut().begin_session(session, false);
        ui.state_mut().cfg.visual = rounds % 2 == 0;
        host.send(Message::Welcome { id: 1, project: "Bad".into(), files: 1 }).unwrap();
        host.send(Message::File { path: "a.tex".into(), bytes: b"Hello".to_vec(), revision: 0 }).unwrap();
        for step in 0..60 {
            let text = ui.state().project.as_ref().unwrap().buffer.clone();
            for _ in 0..=dice(3) {
                // Most of the time, do not end the session too soon.
                let message = any_message(&mut dice, &text)
                    .filter(|m| step > 40 || matches!(m, Message::Edit { path, .. } | Message::Cursor { path, .. } if path == "a.tex"));
                if let Some(message) = message {
                    let _ = host.send(message);
                    if step <= 40 {
                        break;
                    }
                }
            }
            ui.run_steps(1);
            // What is typed here is never confirmed.
            while sent.try_recv().is_ok() {}
            let Some(share) = ui.state().share.as_ref() else { break };
            assert!(share.people.len() <= collab::MOST_PEOPLE);
        }
        if let Some(root) = ui.state().project.as_ref().map(|p| p.root.clone()).filter(|r| *r != dir) {
            copies.push(root);
        }
        ui.state_mut().share = None;
    }
    println!("{rounds} sessions");
    ui.state_mut().close_project();
    copies.dedup();
    for folder in copies.into_iter().chain([dir]) {
        let _ = fs::remove_dir_all(folder);
    }
}

#[test]
fn a_file_that_is_not_shared_is_kept_when_a_guest_makes_one_with_its_name() {
    use collab::{Message, Session};
    let (dir, mut ui) = open_app("overwrite");
    fs::write(dir.join("old.tex"), b"caf\xe9").unwrap();
    let (session, host, _sent) = Session::for_test();
    ui.state_mut().begin_session(session, false);
    host.send(Message::Welcome { id: 1, project: "Mine".into(), files: 0 }).unwrap();
    ui.run_steps(2);
    let root = ui.state().project.as_ref().unwrap().root.clone();
    fs::write(root.join("old.tex"), b"caf\xe9").unwrap();
    // A file in the way of a folder is reported, but does not end the session.
    host.send(Message::File { path: "old.tex/x.tex".into(), bytes: Vec::new(), revision: 0 }).unwrap();
    host.send(Message::File { path: "old.tex".into(), bytes: b"new".to_vec(), revision: 0 }).unwrap();
    ui.run_steps(2);
    assert!(ui.state().share.is_some());
    assert_eq!(fs::read(root.join("old-mine.tex")).unwrap(), b"caf\xe9");
    assert_eq!(fs::read(root.join("old.tex")).unwrap(), b"new");
    for dir in [dir, root] {
        let _ = fs::remove_dir_all(dir);
    }
}
