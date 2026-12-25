// Pictures that are pasted, dropped or opened.

use super::*;

#[test]
fn pasted_images_are_saved_in_the_project() {
    let (dir, mut ui) = open_document("image", "world");
    let image = egui::ColorImage::filled([8, 6], egui::Color32::RED);
    ui.event(Event::PasteImage(std::sync::Arc::new(image)));
    ui.run_steps(5);
    let text = source(&ui);
    assert!(text.contains("\\usepackage{graphicx}") && text.contains("{images/image-1.png}"), "{text}");
    let saved = fs::read(dir.join("images/image-1.png")).unwrap();
    assert!(saved.starts_with(b"\x89PNG"));
    ui.event(Event::Text("A plot".into()));
    ui.run_steps(5);
    assert!(source(&ui).contains("\\caption{A plot}"), "the caption should be selected");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn dropped_pictures_are_converted_and_turned() {
    #[derive(Debug)]
    struct Dropped(PathBuf);
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            fs::read(&self.0).map_err(|e| e.to_string())
        }
    }
    let (dir, mut ui) = open_document("drop", "world");
    let other = dir.with_extension("elsewhere");
    fs::create_dir_all(&other).unwrap();
    image::RgbImage::new(4, 4).save(other.join("from a site.webp")).unwrap();
    fs::write(other.join("phone.jpg"), crate::images::tests::photo(6)).unwrap();
    fs::write(other.join("IMG_1.heic"), b"\0\0\0\x24ftypheic\0\0\0\0").unwrap();
    let drop = |ui: &mut Harness<App>, names: &[&str]| {
        ui.input_mut().dropped_files = names.iter().map(|name| std::sync::Arc::new(Dropped(other.join(name))) as _).collect();
        ui.run_steps(1);
        finish_work(ui);
    };
    drop(&mut ui, &["from a site.webp", "phone.jpg"]);
    let text = source(&ui);
    let places =
        ["{images/from-a-site.png}", "{images/phone.jpg}"].map(|name| text.find(name).unwrap_or_else(|| panic!("{name} is not in {text}")));
    assert!(places[0] < places[1]);
    let photo = image::open(dir.join("images/phone.jpg")).unwrap();
    assert_eq!((photo.width(), photo.height()), (48, 80));
    drop(&mut ui, &["IMG_1.heic"]);
    assert_eq!(source(&ui), text);
    assert!(ui.state().toast.as_ref().is_some_and(|(message, error, _)| *error && message.contains("format of iPhones")));
    // The repair for a photo that was in the project before.
    fs::write(dir.join("old.jpg"), crate::images::tests::photo(8)).unwrap();
    ui.state_mut().repair(&crate::help::Fix { label: "Turn it".into(), change: crate::help::Change::Turn("old.jpg".into()) });
    let photo = image::open(dir.join("old.jpg")).unwrap();
    assert_eq!((photo.width(), photo.height()), (48, 80));
    let _ = fs::remove_dir_all(other);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn pictures_open_in_a_viewer_and_can_be_inserted() {
    let (dir, mut ui) = open_document("picture", "world");
    fs::create_dir_all(dir.join("images")).unwrap();
    image::RgbImage::from_pixel(40, 20, image::Rgb([200, 30, 30])).save(dir.join("images/plot.png")).unwrap();
    fs::write(dir.join("images/broken.png"), "no picture").unwrap();
    ui.state_mut().project.as_mut().unwrap().refresh();
    let wait = |ui: &mut Harness<App>, label: &str| {
        let started = Instant::now();
        while started.elapsed() < PATIENCE {
            ui.run_steps(1);
            if ui.query_by_label(label).is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{label} did not appear");
    };
    ui.run_steps(20);
    ui.get_by_role_and_label(Role::ListItem, "broken.png").click();
    wait(&mut ui, "This image cannot be shown");
    ui.get_by_role_and_label(Role::ListItem, "plot.png").click();
    wait(&mut ui, "40 × 20 pixels");
    // The document stays open behind it, and the picture goes to the cursor.
    ui.get_by_role_and_label(Role::Button, "Add to document").click();
    ui.run_steps(5);
    finish_work(&mut ui);
    assert!(source(&ui).contains("\\includegraphics") && source(&ui).contains("images/plot.png"), "{}", source(&ui));
    assert!(ui.state().picture.is_none());
    ui.get_by_role_and_label(Role::ListItem, "plot.png").click();
    wait(&mut ui, "40 × 20 pixels");
    ui.key_press(Key::Escape);
    ui.run_steps(3);
    assert!(ui.state().picture.is_none());
    // It has a tab of its own, which shows one picture after the other.
    let tabs = |ui: &Harness<App>| ui.state().project.as_ref().unwrap().tabs.iter().map(|t| t.rel.clone()).collect::<Vec<_>>();
    assert_eq!(tabs(&ui), ["main.tex", "images/plot.png"]);
    ui.get_by_role_and_label(Role::Tab, "plot.png").click();
    ui.run_steps(5);
    ui.get_by_role_and_label(Role::Button, "Show broken.png").click();
    ui.run_steps(5);
    assert_eq!(tabs(&ui), ["main.tex", "images/broken.png"]);
    ui.key_press(Key::ArrowRight);
    ui.run_steps(5);
    assert_eq!(ui.state().picture.as_deref(), Some("images/plot.png"));
    // The text can be closed while the picture stays, and the other way round.
    ui.state_mut().close_tab("main.tex");
    ui.run_steps(5);
    assert!(ui.state().project.as_ref().unwrap().active.is_none() && ui.state().picture.is_some());
    ui.key_press(Key::Escape);
    ui.run_steps(3);
    assert!(ui.state().picture.is_some(), "there is nothing else to show");
    assert!(ui.state_mut().select_file("main.tex"));
    ui.state_mut().close_tab("images/plot.png");
    ui.run_steps(5);
    assert_eq!(tabs(&ui), ["main.tex"]);
    assert!(ui.state().picture.is_none());
    ui.state_mut().close_tab("main.tex");
    ui.run_steps(5);
    assert!(tabs(&ui).is_empty());
    let _ = fs::remove_dir_all(dir);
}
