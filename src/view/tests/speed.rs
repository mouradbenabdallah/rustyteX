// Very long files. How long one frame takes in them can be measured with
// `cargo test --release -- --ignored very_long --nocapture`

use std::collections::HashSet;

use eframe::egui::{Color32, FullOutput, Shape};

use super::*;
use crate::{highlight, latex, math, theme};

/// Draws like the real window. The other tests also build what screen readers need, for every line.
struct Window {
    ctx: egui::Context,
    app: App,
    time: f64,
    dir: PathBuf,
}

impl Window {
    fn open(text: &str) -> Self {
        let dir = project::unique_dir(&std::env::temp_dir(), "rustytex-ui-long");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.tex"), text).unwrap();
        let ctx = egui::Context::default();
        let cfg = Config { check_updates: false, live_preview: false, spelling: Language::French, ..Default::default() };
        let mut app = App::new(&ctx, cfg, Some(dir.join("main.tex")));
        app.texbin = None;
        Self { ctx, app, time: 0.0, dir }
    }

    fn draw(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 1.0 / 60.0;
        let screen_rect = Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(1380.0, 880.0)));
        let input = egui::RawInput { screen_rect, events, time: Some(self.time), ..Default::default() };
        self.ctx.run_ui(input, |ui| self.app.update(ui))
    }

    fn time(&mut self, events: Vec<Event>) -> Duration {
        let started = Instant::now();
        let output = self.draw(events);
        assert!(!self.ctx.tessellate(output.shapes, output.pixels_per_point).is_empty());
        started.elapsed()
    }

    /// The middle and the longest time of some frames.
    fn measure(&mut self, name: &str, events: impl Fn() -> Vec<Event>) {
        let mut times: Vec<Duration> = (0..21).map(|_| self.time(events())).collect();
        times.sort();
        println!("  {name:32} {:?}, at most {:?}", times[10], times[20]);
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A document with that many lines, and the place of its middle.
fn document(lines: usize) -> (String, usize) {
    let mut text = "\\documentclass{article}\n\\begin{document}\n".to_owned();
    let mut middle = 0;
    for i in 0..lines {
        if i == lines / 2 {
            middle = text.chars().count();
        }
        text += "Un \\textbf{rapport} de projet, avec du texte $x^2$ et une référence~\\cite{knuth} dans chaque ligne.\n";
    }
    (text + "\\end{document}\n", middle)
}

/// The colors of the text in the visible lines of the editor.
fn visible_colors(output: &FullOutput) -> HashSet<Color32> {
    let mut colors = HashSet::new();
    for shape in &output.shapes {
        let Shape::Text(text) = &shape.shape else {
            continue;
        };
        if text.galley.text().starts_with("\\documentclass") {
            let visible = text.galley.rows.iter().filter(|row| shape.clip_rect.y_range().contains(text.pos.y + row.pos.y + 5.0));
            colors.extend(visible.flat_map(|row| row.visuals.mesh.vertices.iter().map(|v| v.color)));
        }
    }
    colors
}

#[test]
fn long_files_have_colors_after_a_jump() {
    let mut window = Window::open(&document(3000).0);
    let p = theme::palette(window.app.cfg.dark);
    let plain = HashSet::from([p.text]);
    for line in [5, 1500, 2990, 700, 760] {
        window.app.goto = Some(editor::Goto::Line(line));
        for frame in 0..30 {
            let colors = visible_colors(&window.draw(Vec::new()));
            assert!(colors != plain && colors.contains(&p.command), "frame {frame} after going to line {line}");
        }
        assert_eq!(window.app.cursor.0, line);
    }
}

#[test]
#[ignore]
fn frames_with_very_long_files() {
    for lines in [1_000, 10_000] {
        let (text, middle) = document(lines);
        let mut window = Window::open(&text);
        println!("{lines} lines, {} KB, the first frame {:?}", text.len() / 1000, window.time(Vec::new()));
        for visual in [false, true] {
            window.app.cfg.visual = visual;
            window.app.goto = Some(editor::Goto::Range(middle..middle, true));
            for _ in 0..60 {
                window.time(Vec::new());
            }
            println!("{} editor", if visual { "visual" } else { "code" });
            window.measure("nothing happens", Vec::new);
            window.measure("writing", || vec![Event::Text("a".into())]);
            let (unit, source, phase) = (egui::MouseWheelUnit::Line, egui::MouseWheelSource::Unknown, egui::TouchPhase::Move);
            let wheel = Event::MouseWheel { unit, delta: vec2(0.0, -3.0), source, phase, modifiers: Modifiers::NONE };
            window.measure("scrolling", || vec![Event::PointerMoved(pos2(500.0, 400.0)), wheel.clone()]);
        }
        assert!(window.app.project.as_ref().unwrap().buffer.contains("aaaaa"));
    }
}

#[test]
#[ignore]
fn parts_of_very_long_files() {
    let (text, _) = document(10_000);
    let measure = |name: &str, work: &mut dyn FnMut()| {
        let mut times: Vec<Duration> = (0..7)
            .map(|_| {
                let started = Instant::now();
                work();
                started.elapsed()
            })
            .collect();
        times.sort();
        println!("  {name:32} {:?}", times[3]);
    };
    let (p, font, visible) = (theme::palette(false), egui::FontId::monospace(14.0), 5_000..5_050);
    let mut colored = highlight::Cache::default();
    colored.show(visible.clone());
    let job = colored.layout(&text, true, font.clone(), p, 700.0);
    println!("{} KB, {} pieces with a color", text.len() / 1000, job.sections.len());
    measure("colors", &mut || {
        let _ = colored.layout("", true, font.clone(), p, 700.0);
        let _ = colored.layout(&text, true, font.clone(), p, 700.0);
    });
    measure("colors of the same text", &mut || drop(colored.layout(&text, true, font.clone(), p, 700.0)));
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let _ = ui.fonts_mut(|fonts| fonts.layout_job(job.clone()));
        measure("place of the letters, same text", &mut || drop(ui.fonts_mut(|fonts| fonts.layout_job(job.clone()))));
        let mut lines = text.match_indices("projet").skip(5_000);
        measure("one line changed", &mut || {
            let mut other = job.clone();
            other.text.replace_range(lines.next().map_or(0..0, |(at, _)| at..at + 1), "x");
            drop(ui.fonts_mut(|fonts| fonts.layout_job(other)));
        });
    });
    let mut speller = Speller::default();
    speller.set_language(Language::French, || {});
    let started = Instant::now();
    while !speller.poll() && started.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(20));
    }
    let part = highlight::lines(&text, &visible);
    measure("spelling", &mut || drop(speller.check(&text, colored.prose(&text, true, &part))));
    measure("headings and labels", &mut || drop(latex::scan(&text, false)));
    measure("formulas", &mut || drop(math::formulas(&text)));
    measure("macros for formulas", &mut || drop(math::preamble(&text)));
}
