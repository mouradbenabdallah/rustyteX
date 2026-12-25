// Finds formulas in the source and renders them with TeX for previews.

use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;

use crate::compile::{tex_command, wait_with_timeout, xelatex_name};
use crate::latex::literal;
use crate::pdf;
use crate::store::patiently;

/// Before trying again if TeX could not run.
const FIRST_PAUSE: Duration = Duration::from_secs(2);
/// Pixels per PDF point in rendered formulas; enough for large text on dense screens.
const PIXELS_PER_POINT: f32 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    /// The formula with its delimiters.
    pub range: Range<usize>,
    pub body: Range<usize>,
    /// On its own line rather than inside text.
    pub display: bool,
    /// The environment, for example `align*`.
    pub environment: Option<String>,
}

impl Formula {
    /// Whether the places still exist in a text that may have changed since they were found.
    pub fn fits(&self, text: &str) -> bool {
        text.get(self.range.clone()).is_some() && text.get(self.body.clone()).is_some()
    }
}

pub const ENVIRONMENTS: [&str; 7] = ["equation", "align", "gather", "multline", "displaymath", "math", "eqnarray"];

/// All complete formulas in a text.
pub fn formulas(text: &str) -> Vec<Formula> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        // The middle of a letter such as é.
        let Some(rest) = text.get(i..) else {
            i += 1;
            continue;
        };
        if let Some(code) = (bytes[i] == b'\\').then(|| literal(text, i)).flatten() {
            i = code.end;
            continue;
        }
        let found = match bytes[i] {
            b'%' => {
                i += rest.find('\n').unwrap_or(rest.len());
                continue;
            }
            b'\\' if rest.starts_with("\\(") => Some((2, "\\)".to_owned(), false, None)),
            b'\\' if rest.starts_with("\\[") => Some((2, "\\]".to_owned(), true, None)),
            b'\\' if rest.starts_with("\\begin{") => {
                let name = rest[7..].split('}').next().unwrap_or("");
                let known = ENVIRONMENTS.contains(&name.trim_end_matches('*'));
                known.then(|| (8 + name.len(), format!("\\end{{{name}}}"), name != "math", Some(name.to_owned())))
            }
            b'\\' => {
                i += 1 + text[i + 1..].chars().next().map_or(0, char::len_utf8);
                continue;
            }
            b'$' if rest.starts_with("$$") => Some((2, "$$".to_owned(), true, None)),
            b'$' => Some((1, "$".to_owned(), false, None)),
            _ => {
                i += bytes[i..].iter().take_while(|b| !b"%\\$".contains(b)).count();
                continue;
            }
        };
        let Some((open, close, display, environment)) = found else {
            i += 1;
            continue;
        };
        let start = i + open;
        match closing(text, start, &close) {
            Some(end) => {
                out.push(Formula { range: i..end + close.len(), body: start..end, display, environment });
                i = end + close.len();
            }
            None => i = start,
        }
    }
    out
}

/// Where `close` ends the formula. Formulas cannot contain blank lines.
fn closing(text: &str, from: usize, close: &str) -> Option<usize> {
    // The same start again means that the end of this one is missing.
    let open = match close {
        "\\)" => "\\(".to_owned(),
        "\\]" => "\\[".to_owned(),
        _ => close.replacen("\\end", "\\begin", 1),
    };
    // Longer ones are a missing end rather than a formula.
    const LONGEST: usize = 20_000;
    let mut i = from;
    while i < text.len().min(from + LONGEST) {
        let rest = &text[i..];
        if rest.starts_with(close) {
            return Some(i);
        }
        if rest.starts_with(&open) {
            return None;
        }
        let c = rest.chars().next()?;
        if c == '\n' && rest[1..].split('\n').next().is_some_and(|line| line.trim().is_empty()) {
            return None;
        }
        i += c.len_utf8();
        if c == '\\' {
            i += text[i..].chars().next().map_or(0, char::len_utf8);
        }
    }
    None
}

/// Removes `\name{…}` or `\name`.
fn without(text: &str, name: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(name) {
        let after = &rest[at + name.len()..];
        if after.starts_with(|c: char| c.is_ascii_alphabetic()) {
            out.push_str(&rest[..at + name.len()]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..at]);
        rest = match after.strip_prefix('{').and_then(|a| a.split_once('}')) {
            Some((_, after)) => after,
            None => after,
        };
    }
    out + rest
}

/// The formula in a form that works inside `$…$`. Also identifies its picture.
pub fn normalized(text: &str, formula: &Formula) -> String {
    let mut body = text[formula.body.clone()].trim().to_owned();
    for name in ["\\label", "\\nonumber", "\\notag"] {
        body = without(&body, name);
    }
    // Comments would hide what follows once the formula is on one line.
    let lines = body.lines().map(|l| l.split("%").next().filter(|start| !start.ends_with('\\')).unwrap_or(l));
    let body = lines.filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n");
    match formula.environment.as_deref().map(|e| e.trim_end_matches('*')) {
        Some("align") => format!("\\begin{{aligned}}{body}\\end{{aligned}}"),
        Some("gather" | "multline") => format!("\\begin{{gathered}}{body}\\end{{gathered}}"),
        Some("eqnarray") => format!("\\begin{{array}}{{rcl}}{body}\\end{{array}}"),
        _ => body,
    }
}

/// The lines of a document that can change how formulas look.
pub fn preamble(document: &str) -> String {
    // The last ones are for tables.
    const PACKAGES: [&str; 14] = [
        "mathtools",
        "physics",
        "bm",
        "siunitx",
        "mathrsfs",
        "cancel",
        "braket",
        "xcolor",
        "amsthm",
        "nicefrac",
        "booktabs",
        "multirow",
        "array",
        "colortbl",
    ];
    let head = document.split("\\begin{document}").next().unwrap_or("");
    let mut out = String::new();
    let mut open = 0i32;
    for line in head.lines() {
        let line = line.trim();
        let defines = ["\\newcommand", "\\renewcommand", "\\DeclareMathOperator", "\\def\\", "\\providecommand"];
        if let Some((options, names)) = line.strip_prefix("\\usepackage").and_then(|l| l.split_once('{')) {
            let names = names.split('}').next().unwrap_or("").split(',').map(str::trim);
            let known: Vec<&str> = names.filter(|n| PACKAGES.contains(n)).collect();
            if !known.is_empty() {
                out.push_str(&format!("\\usepackage{options}{{{}}}\n", known.join(",")));
            }
            continue;
        }
        if open > 0 || defines.iter().any(|d| line.starts_with(d)) {
            out.push_str(line);
            out.push('\n');
            open += line.matches('{').count() as i32 - line.matches('}').count() as i32;
            open = open.max(0);
        }
    }
    out
}

pub struct Picture {
    size: [usize; 2],
    /// Opacity of the ink, from 0 to 255.
    ink: Vec<u8>,
    /// Size and depth below the baseline, in points, at a text size of 10 points.
    width: f32,
    height: f32,
    depth: f32,
}

/// A picture, or what is wrong with the formula. None if TeX did not get to it, which is not the
/// fault of the formula.
type Outcome = Option<Result<Picture, String>>;

/// Renders formulas. A mistake can end TeX, so the formulas after it need another run.
fn render(texbin: &Path, preamble: &str, list: &[(String, bool)]) -> Vec<Outcome> {
    const MOST_RUNS: usize = 12;
    let mut out: Vec<Outcome> = list.iter().map(|(formula, _)| Some(Err(loose_brace(formula)?.to_owned()))).collect();
    let mut idle = false;
    for _ in 0..MOST_RUNS {
        let open: Vec<usize> = (0..list.len()).filter(|i| out[*i].is_none()).collect();
        if open.is_empty() {
            break;
        }
        let part: Vec<&(String, bool)> = open.iter().map(|i| &list[*i]).collect();
        let results = render_once(texbin, preamble, &part);
        if results.iter().all(Option::is_none) {
            if idle {
                break;
            }
            // There may be no memory for TeX, but mostly only for a moment.
            idle = true;
            std::thread::sleep(Duration::from_millis(300));
        }
        for (i, result) in open.into_iter().zip(results) {
            out[i] = result;
        }
    }
    out
}

/// With such a mistake, TeX would take the formulas that follow for a part of this one.
fn loose_brace(formula: &str) -> Option<&'static str> {
    let mut open = 0;
    let mut letters = formula.chars();
    while let Some(c) = letters.next() {
        match c {
            '\\' => drop(letters.next()),
            '{' => open += 1,
            '}' if open == 0 => return Some(t!("There is one } too many")),
            '}' => open -= 1,
            _ => {}
        }
    }
    (open > 0).then(|| t!("A } is missing"))
}

fn render_once(texbin: &Path, preamble: &str, list: &[&(String, bool)]) -> Vec<Outcome> {
    let mut source = format!(
        "\\documentclass{{article}}\n\\usepackage{{amsmath,amssymb}}\n{preamble}\n\\pagestyle{{empty}}\n\
         \\begin{{document}}\n\\hoffset=-1in \\voffset=-1in\n"
    );
    for (i, (formula, display)) in list.iter().enumerate() {
        let style = if *display { "\\displaystyle " } else { "" };
        // TeX gives up after 100 mistakes, and counts again from the end of a paragraph.
        source.push_str(&format!(
            "\\typeout{{FORMULA {i}}}\n\\setbox0\\hbox{{${style}{formula}$}}\n\
             \\typeout{{SIZE \\the\\wd0 \\space\\the\\ht0 \\space\\the\\dp0}}\n\
             \\pdfpagewidth=\\dimexpr\\wd0+2pt\\relax \\pdfpageheight=\\dimexpr\\ht0+\\dp0+2pt\\relax\n\
             \\shipout\\vbox{{\\kern1pt\\hbox{{\\kern1pt\\box0}}}}\\setbox0\\vbox{{\\noindent\\par}}\n"
        ));
    }
    source.push_str("\\typeout{FORMULA end}\n\\end{document}\n");

    let all = |outcome: fn(&str) -> Outcome, message: &str| list.iter().map(|_| outcome(message)).collect::<Vec<_>>();
    let nothing = || all(|_| None, "");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("rustytex-math-{}-{stamp}", std::process::id()));
    if fs::create_dir_all(&dir).and_then(|_| fs::write(dir.join("f.tex"), source)).is_err() {
        return nothing();
    }
    let run = tex_command(&texbin.join(xelatex_name()), texbin)
        .args(["-interaction=nonstopmode", "-no-shell-escape", "f.tex"])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let timed_out = run.is_ok_and(|mut child| wait_with_timeout(&mut child).1);
    let log = patiently(|| fs::read(dir.join("f.log"))).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let bytes = Arc::new(patiently(|| fs::read(dir.join("f.pdf"))).unwrap_or_default());
    let _ = fs::remove_dir_all(&dir);

    // Without this, TeX was ended by the system, for example because there is no memory left.
    let ended = log.contains("\nOutput written on ") || log.contains("\nNo pages of output");
    let complete = bytes.trim_ascii_end().ends_with(b"%%EOF");
    let parts: Vec<&str> = (0..list.len())
        .map_while(|i| log.split(&format!("FORMULA {i}\n")).nth(1))
        .map(|p| p.split("\nFORMULA ").next().unwrap_or(p))
        .collect();
    let mistake = |part: &str| part.lines().find_map(|l| l.strip_prefix("! ")).map(str::to_owned);
    if parts.is_empty() {
        // The commands that the document defines have a mistake.
        return mistake(&log).filter(|_| ended).map_or_else(nothing, |mistake| all(|m| Some(Err(m.to_owned())), &mistake));
    }

    let mut page = 0;
    let mut out = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let size: Vec<f32> = part
            .split("SIZE ")
            .nth(1)
            .and_then(|s| s.lines().next())
            .map(|l| l.split_whitespace().filter_map(|n| n.trim_end_matches("pt").parse().ok()).collect())
            .unwrap_or_default();
        let shipped = part.contains(&format!("[{}", page + 1)) || !size.is_empty();
        let this = page;
        page += usize::from(shipped);
        if let Some(mistake) = mistake(part) {
            out.push(Some(Err(mistake)));
            continue;
        }
        let last = i + 1 == parts.len() && !log.contains("FORMULA end\n");
        let [width, height, depth] = size[..] else {
            let known = !last || ended || timed_out;
            out.push(known.then(|| {
                Err(if timed_out && last { t!("This formula takes too long.") } else { t!("This formula cannot be shown.") }.to_owned())
            }));
            continue;
        };
        if width <= 0.0 {
            out.push(Some(Err(t!("This formula is empty.").into())));
            continue;
        }
        if !complete {
            out.push(None);
            continue;
        }
        let picture = pdf::render_page(bytes.clone(), this, ((width + 2.0) * PIXELS_PER_POINT) as u32).map(|page| Picture {
            size: page.size,
            ink: page.rgba.as_chunks::<4>().0.iter().map(|p| 255 - p[1]).collect(),
            width: width + 2.0,
            height: height + depth + 2.0,
            depth: depth + 1.0,
        });
        out.push(Some(picture));
    }
    out.resize_with(list.len(), || None);
    out
}

#[derive(Clone)]
pub enum Shown {
    Waiting,
    Ready { texture: egui::TextureHandle, size: egui::Vec2, depth: f32 },
    Failed(String),
}

type Key = (String, bool);
type Rendered = Vec<(Key, Outcome)>;

/// Rendered formulas, made in the background when they are first needed.
#[derive(Default)]
pub struct Formulas {
    /// Pictures, and when each was last used.
    done: HashMap<Key, (Shown, Instant)>,
    queue: Vec<Key>,
    running: Option<Receiver<Rendered>>,
    /// Those that TeX did not get to, and when to try again. It takes longer every time.
    later: Option<(Instant, Vec<Key>)>,
    pause: Duration,
    preamble: String,
}

impl Formulas {
    /// Uses the macros of a document. Changing them renders everything again.
    pub fn set_preamble(&mut self, preamble: String) -> bool {
        let changed = self.preamble != preamble;
        if changed {
            *self = Self { preamble, ..Self::default() };
        }
        changed
    }

    pub fn get(&mut self, formula: &str, display: bool) -> Shown {
        let key = (formula.to_owned(), display);
        if let Some((shown, used)) = self.done.get_mut(&key) {
            *used = Instant::now();
            return shown.clone();
        }
        self.queue.push(key.clone());
        self.done.insert(key, (Shown::Waiting, Instant::now()));
        Shown::Waiting
    }

    /// Only the newest unfinished request matters while typing.
    pub fn forget_waiting(&mut self) {
        for key in self.queue.drain(..) {
            self.done.remove(&key);
        }
    }

    /// Collects finished pictures and starts the next batch. Returns whether something changed.
    pub fn update(&mut self, ctx: &egui::Context, texbin: Option<&PathBuf>) -> bool {
        let mut changed = false;
        if let Some(result) = self.running.as_ref().map(|rx| rx.try_recv()) {
            match result {
                Ok(list) => {
                    self.running = None;
                    changed = true;
                    // Typing in a formula leaves many old versions behind.
                    if self.done.len() > 500 {
                        self.done.retain(|_, (_, used)| used.elapsed().as_secs() < 20);
                    }
                    let mut lost = Vec::new();
                    for (key, outcome) in list {
                        let Some(result) = outcome else {
                            lost.push(key);
                            continue;
                        };
                        let shown = match result {
                            Ok(picture) => {
                                let pixels = picture.ink.iter().map(|a| egui::Color32::from_white_alpha(*a)).collect();
                                let image = egui::ColorImage::new(picture.size, pixels);
                                Shown::Ready {
                                    texture: ctx.load_texture("formula", image, egui::TextureOptions::LINEAR),
                                    size: egui::vec2(picture.width, picture.height),
                                    depth: picture.depth,
                                }
                            }
                            Err(message) => Shown::Failed(message),
                        };
                        self.done.insert(key, (shown, Instant::now()));
                    }
                    self.pause = if lost.is_empty() { Duration::ZERO } else { (self.pause * 2).clamp(FIRST_PAUSE, 30 * FIRST_PAUSE) };
                    if !lost.is_empty() {
                        self.later = Some((Instant::now() + self.pause, lost));
                        ctx.request_repaint_after(self.pause);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.running = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some((_, lost)) = self.later.take_if(|(when, _)| *when <= Instant::now()) {
            let done = &self.done;
            self.queue.extend(lost.into_iter().filter(|key| matches!(done.get(key), Some((Shown::Waiting, _)))));
        }
        let Some(texbin) = texbin.filter(|_| self.running.is_none() && !self.queue.is_empty()) else {
            return changed;
        };
        let batch: Vec<Key> = self.queue.drain(..self.queue.len().min(60)).collect();
        let (tx, rx) = mpsc::channel();
        let (texbin, preamble, ctx) = (texbin.clone(), self.preamble.clone(), ctx.clone());
        std::thread::spawn(move || {
            let results = render(&texbin, &preamble, &batch);
            let _ = tx.send(batch.into_iter().zip(results).collect());
            ctx.request_repaint();
        });
        self.running = Some(rx);
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_formulas_and_skips_look_alikes() {
        let text = "é $x$ \\$5 % $né$\n\\[y\\] \\begin{align*}a&=b\\\\\\end{align*} $$z$$ \\(w\\) $open\n\nend";
        let found: Vec<_> = formulas(text).into_iter().map(|f| (&text[f.body.clone()], f.display)).collect();
        assert_eq!(found, [("x", false), ("y", true), ("a&=b\\\\", true), ("z", true), ("w", false)]);
        let code = "\\verb|$no$| \\verb$no$ \\begin{lstlisting}\necho $PATH $HOME\n\\end{lstlisting} $v$";
        assert_eq!(formulas(code).into_iter().map(|f| &code[f.body]).collect::<Vec<_>>(), ["v"]);
    }

    #[test]
    fn prepares_formulas_for_rendering() {
        let text = "\\begin{align}a&=b \\label{eq:x}\\\\ % note\nc&=d\\nonumber\\end{align}";
        let normal = normalized(text, &formulas(text)[0]);
        assert_eq!(normal, "\\begin{aligned}a&=b \\\\ \nc&=d\\end{aligned}");
        let document = "\\newcommand{\\R}{\\mathbb{R}}\n\\usepackage{geometry}\n\\usepackage{graphicx, bm,booktabs}\n\\title{x}\\begin{document}\\newcommand{\\no}{}";
        assert_eq!(preamble(document), "\\newcommand{\\R}{\\mathbb{R}}\n\\usepackage{bm,booktabs}\n");
    }

    #[test]
    fn renders_a_batch_and_reports_mistakes() {
        let Some(texbin) = crate::compile::find_texbin() else {
            return;
        };
        let formulas = |list: &[(&str, bool)]| list.iter().map(|(f, d)| ((*f).to_owned(), *d)).collect::<Vec<_>>();
        // The third and the fourth would end TeX or take what follows, and the fifth has more than
        // 100 mistakes.
        let many = "\\nothing".repeat(120);
        let list = formulas(&[
            ("\\frac{a}{b}", true),
            ("\\undefinedthing", false),
            ("\\frac{a}{b", false),
            ("a}\\csname @@end\\endcsname", false),
            (&many, false),
            ("\\R^2", false),
        ]);
        let start = std::time::Instant::now();
        let out = render(&texbin, "\\newcommand{\\R}{\\mathbb{R}}\n", &list);
        println!("rendered in {:?}", start.elapsed());
        let result = |i: usize| out[i].as_ref().unwrap_or_else(|| panic!("TeX did not get to formula {i}")).as_ref();
        let message = |i: usize| result(i).err().map(String::as_str);
        let fraction = result(0).unwrap();
        assert!(fraction.height > 18.0 && fraction.depth > 5.0, "{} {}", fraction.height, fraction.depth);
        assert!(fraction.ink.iter().any(|a| *a > 200));
        assert_eq!(message(1), Some("Undefined control sequence."));
        assert_eq!(message(2), Some("A } is missing"));
        assert_eq!(message(3), Some("There is one } too many"));
        assert_eq!(message(4), Some("Undefined control sequence."));
        assert!(result(5).unwrap().width > 8.0);
        // One that ends TeX does not take the others with it.
        let list =
            formulas(&[("x", false), ("\\csname @@end\\endcsname", false), ("y", false), ("\\input{no-such-file}", false), ("z", false)]);
        let works: Vec<bool> = render(&texbin, "", &list).into_iter().map(|o| o.expect("not reached").is_ok()).collect();
        assert_eq!(works, [true, false, true, false, true]);
        // A mistake in what the document defines is not the fault of a formula, but trying again does not help.
        let broken = render(&texbin, "\\newcommand{\\a}{", &formulas(&[("x", false)]));
        assert!(broken[0].as_ref().is_some_and(|r| r.is_err()));
        assert!(render(Path::new("no-tex-here"), "", &list).iter().all(Option::is_none));
        // A missing `$` can make a formula of a whole paragraph. Larger pictures would end the program.
        let long = render(&texbin, "", &[("abc+".repeat(400) + "d", false)]);
        let long = long[0].as_ref().unwrap().as_ref().unwrap();
        assert!(long.width > 5000.0 && long.size[0] <= 4096, "{} {:?}", long.width, long.size);
    }

    #[test]
    fn formulas_are_tried_again_when_tex_could_not_run() {
        let Some(texbin) = crate::compile::find_texbin() else {
            return;
        };
        let (ctx, mut formulas) = (egui::Context::default(), Formulas::default());
        assert!(matches!(formulas.get("x^2", false), Shown::Waiting));
        let started = Instant::now();
        let mut texbin = Some(PathBuf::from("no-tex-here")).into_iter().chain(std::iter::repeat(texbin));
        let mut now = texbin.next().unwrap();
        loop {
            formulas.update(&ctx, Some(&now));
            if formulas.later.is_some() {
                now = texbin.next().unwrap();
            }
            match formulas.get("x^2", false) {
                Shown::Ready { .. } => break,
                Shown::Failed(message) => panic!("{message}"),
                Shown::Waiting => assert!(started.elapsed() < Duration::from_secs(60), "never tried again"),
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(started.elapsed() > FIRST_PAUSE && formulas.pause.is_zero());
    }
}
