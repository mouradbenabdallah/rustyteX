// One chapter that is compiled before the rest.

use super::*;

#[test]
fn a_chapter_alone_looks_like_in_the_document() {
    let Some(texbin) = find_texbin() else {
        return;
    };
    let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-chapters");
    fs::create_dir_all(dir.join("part 3")).unwrap();
    for (name, text) in long_report() {
        fs::write(dir.join(name), text).unwrap();
    }
    let (main, stop, mut folder) = (dir.join("main.tex"), Stop::default(), BuildFolder::new());
    let edit = |name: &str, old: &str, new: &str| {
        let text = fs::read_to_string(dir.join(name)).unwrap();
        assert!(text.contains(old));
        fs::write(dir.join(name), text.replacen(old, new, 1)).unwrap();
    };
    let before = complete(&mut folder, &dir, &texbin).pages.len();
    // Nothing to start from yet.
    edit("c1.tex", "Some words", "Other words");
    assert!(folder.draft(&dir, &main, &texbin, &stop).is_none());
    complete(&mut folder, &dir, &texbin);
    folder.prepare(&dir, &main, &texbin, &stop);
    assert!(folder.draft(&dir, &main, &texbin, &stop).is_none(), "nothing changed");
    for name in ["front.tex", "c1.tex", "c3.tex", "part 3/deep.tex", "c5.tex", "c6.tex", "end.tex"] {
        let old = if name.starts_with('c') {
            "Some words"
        } else if name == "end.tex" {
            "Last"
        } else if name == "front.tex" {
            "all"
        } else {
            "nested"
        };
        edit(name, old, "Changed");
        let (draft, sync) = folder.draft(&dir, &main, &texbin, &stop).unwrap_or_else(|| panic!("no draft of {name}"));
        let document = complete(&mut folder, &dir, &texbin);
        let (a, b) = (drawn(&draft), drawn(&document));
        assert_eq!(a.len(), b.len(), "{name}");
        let different: Vec<usize> = (0..a.len()).filter(|i| a[*i] != b[*i]).collect();
        assert!(different.is_empty(), "{name}: pages {different:?} of {}", a.len());
        // Clicking leads to the same places.
        let real = &folder.base.as_ref().unwrap().sync;
        for line in [2, 3, 4] {
            assert_eq!(sync.place_of(name, line), real.place_of(name, line), "{name}");
        }
        let page = sync.place_of("c7.tex", 3).unwrap();
        assert_eq!(Some(page), real.place_of("c7.tex", 3));
    }
    // One page more. The pages after it move, and get their numbers with the complete document.
    edit("c2.tex", "Some", "\\clearpage Some");
    let (draft, _) = folder.draft(&dir, &main, &texbin, &stop).unwrap();
    assert_eq!((draft.pages.len(), complete(&mut folder, &dir, &texbin).pages.len()), (before + 1, before + 1));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn chapters_that_need_each_other_are_compiled_together() {
    let Some(texbin) = find_texbin() else {
        return;
    };
    let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-together");
    fs::create_dir_all(dir.join("part 3")).unwrap();
    for (name, text) in long_report() {
        // The second chapter changes how all later ones look.
        let text = if name == "c2.tex" { format!("{text}\\appendix\n\\newcommand{{\\late}}{{Later}}\n") } else { text };
        let text = if name == "c4.tex" { format!("{text}\\late\n") } else { text };
        fs::write(dir.join(name), text).unwrap();
    }
    let (main, stop, mut folder) = (dir.join("main.tex"), Stop::default(), BuildFolder::new());
    complete(&mut folder, &dir, &texbin);
    folder.prepare(&dir, &main, &texbin, &stop);
    let change = |name: &str, more: &str| {
        let text = fs::read_to_string(dir.join(name)).unwrap();
        fs::write(dir.join(name), text + more).unwrap();
    };
    change("c1.tex", "More.\n");
    assert!(folder.draft(&dir, &main, &texbin, &stop).is_some());
    // A mistake is explained by the complete run.
    change("c1.tex", "\\unknown\n");
    assert!(folder.draft(&dir, &main, &texbin, &stop).is_none());
    let text = fs::read_to_string(dir.join("c1.tex")).unwrap();
    fs::write(dir.join("c1.tex"), text.replace("\\unknown", "")).unwrap();
    assert!(folder.draft(&dir, &main, &texbin, &stop).is_some());
    complete(&mut folder, &dir, &texbin);
    // The definition is missing here, and the numbers would be wrong.
    for _ in 0..2 {
        change("c4.tex", "More.\n");
        assert!(folder.draft(&dir, &main, &texbin, &stop).is_none());
        complete(&mut folder, &dir, &texbin);
    }
    assert!(folder.no_drafts);
    let _ = fs::remove_dir_all(dir);
}
