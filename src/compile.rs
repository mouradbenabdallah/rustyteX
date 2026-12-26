// Native XeTeX compilation for a project folder on disk.

mod bibliography;
mod folder;
#[cfg(test)]
mod tests;
mod tex;
pub mod typst;

pub use bibliography::*;
pub use folder::*;
pub use tex::*;

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::chapters::{self, Base};
use crate::kept::{self, Place, Row};
use crate::pdf::Document;
use crate::pictures::Pictures;
use crate::preamble::Preamble;
use crate::store::{patiently, reason};
use crate::synctex::SyncTex;

pub const MAX_PASSES: u32 = 4;

pub struct CompileResult {
    pub ok: bool,
    pub status: i32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub passes: u32,
    pub log: String,
    pub pdf: Option<Vec<u8>>,
    /// Links between the PDF and the source files.
    pub sync: Option<SyncTex>,
    pub elapsed_ms: u128,
}

fn needs_rerun(log: &str) -> bool {
    let l = log.to_lowercase();
    if l.contains("no file ") && (l.contains(".toc") || l.contains(".out") || l.contains(".bbl")) {
        return true;
    }
    const NEEDLES: [&str; 6] = [
        "rerun to get",
        "label(s) may have changed",
        "there were undefined references",
        "undefined references",
        "undefined citations",
        "rerunfilecheck warning",
    ];
    NEEDLES.iter().any(|n| l.contains(n))
}

/// Turns the pages of the last run into the PDF, which takes longer than a run of XeTeX if there
/// are pictures. Leaves out the first `from` pages. Returns what is wrong with the pictures, or with
/// everything, as lines for the log.
fn write_pdf(
    texbin: &Path,
    project: &Path,
    out_dir: &Path,
    job: &str,
    pictures: Option<&mut Pictures>,
    from: usize,
) -> Result<String, String> {
    let pages = out_dir.join(format!("{job}.xdv"));
    let report = out_dir.join("__pdf.log");
    // Whether it worked, what it wrote, and whether it crashed.
    let run = |options: &[&str], pages: &Path| -> Result<(bool, String, bool), String> {
        let start = || {
            let out = File::create(&report)?;
            let err = out.try_clone()?;
            let program = texbin.join(format!("xdvipdfmx{}", std::env::consts::EXE_SUFFIX));
            let mut command = tex_command(&program, texbin);
            command.args(options).arg("-o").arg(out_dir.join(format!("{job}.pdf"))).arg(pages);
            command.current_dir(project).stdin(Stdio::null()).stdout(out).stderr(err).spawn()
        };
        let mut child = start().map_err(|e| not_started("LaTeX", &e))?;
        let (code, timed_out) = wait_with_timeout(&mut child);
        let mut text = read_lossy(&report);
        if timed_out {
            text.push_str("\nWriting the PDF timed out.\n");
        }
        Ok((code == Some(0) && !timed_out, text, crashed(code) && !timed_out))
    };
    // The options that XeTeX uses, but with less effort for compressing text, which saves little.
    let range = format!("{}-", from + 1);
    let mut options = vec!["-q", "-E", "-z", "3"];
    if from > 0 {
        options.extend(["-s", &range]);
    }
    let mut flaws = String::new();
    if let Some(pictures) = pictures {
        let bytes = fs::read(&pages).unwrap_or_default();
        let target = out_dir.join("__ready.xdv");
        // One damaged picture stops everything, so the second time a gray box is in its place.
        for _ in 0..2 {
            let ready = pictures.replace(&bytes, project).filter(|ready| fs::write(&target, ready).is_ok());
            let worked = run(&options, if ready.is_some() { &target } else { &pages })?.0;
            flaws = pictures.flaws(&bytes, project);
            if worked {
                return Ok(flaws);
            }
            if !pictures.leave_out(&bytes, project) {
                break;
            }
        }
    }
    // Something is wrong with the document, or with our pictures: do it the usual way.
    let (success, mut text, crashed) = run(&options, &pages)?;
    if success {
        return Ok(flaws);
    }
    if text.contains("Cannot proceed without .vf or \"physical\" font") {
        // It names the font only when asked for details.
        for font in fonts_in(&run(&["-vv", "-E"], &pages)?.1) {
            text.push_str(&format!("\n! Font file `{font}.pfb' not found.\n"));
        }
    }
    // It does not say which picture is damaged, and on Linux it crashes then.
    text.push_str(&flaws);
    if no_memory(&text) {
        text.push_str(&needs_memory());
    }
    if !text.contains("\n! ") {
        let last = text.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or("nothing");
        text = if crashed { text + &crash() } else { format!("{text}\n! The PDF could not be made: {last}\n") };
    }
    Err(text)
}

fn fonts_in(report: &str) -> Vec<String> {
    let mut fonts: Vec<String> = Vec::new();
    for line in report.lines() {
        let name = line.split_once("Could not locate a virtual/physical font for TFM \"").and_then(|(_, rest)| rest.split('"').next());
        if let Some(name) = name.filter(|n| !fonts.iter().any(|f| f == n)) {
            fonts.push(name.to_owned());
        }
    }
    fonts
}

/// Compiles once in a new folder.
#[cfg(test)]
pub fn compile_project(project: &Path, root: &Path, texbin: &Path) -> CompileResult {
    compile_in(&mut BuildFolder::new(), project, root, texbin, &Stop::default())
}

/// Compiles the project in `project` with `root` as the main file. Output goes to `folder`
/// so the user's project folder stays clean.
pub fn compile_in(folder: &mut BuildFolder, project: &Path, root: &Path, texbin: &Path, stop: &Stop) -> CompileResult {
    if crate::project::is_typst(&root.to_string_lossy()) {
        return typst::compile_typst(folder, project, root, stop);
    }
    let started = Instant::now();
    let document = Some((project.to_owned(), root.to_owned()));
    folder.open(project, root);
    if let Some(place) = &folder.place {
        // The notes change now. If the program ends before it is done, they are of no use.
        place.forget();
    }
    if !folder.is_whole() {
        folder.clear();
    }
    let known = folder.made_for.is_some();
    let format = folder.preamble.as_ref().and_then(|p| p.format(project, root, texbin));
    let mut result = compile_once(folder, known, project, root, texbin, format.as_deref(), stop);
    if format.is_some() && !result.ok && !stop.requested() {
        // Only a normal run can say what is wrong with the document.
        result = compile_once(folder, known, project, root, texbin, None, stop);
        if let Some(preamble) = folder.preamble.as_mut().filter(|_| result.ok) {
            preamble.refuse();
        }
    }
    if known && !result.ok && !stop.requested() && blames_notes(&result.log) {
        folder.clear();
        result = compile_once(folder, false, project, root, texbin, None, stop);
    }
    let moment = |log: &str| no_memory(log) || log.lines().any(|line| crate::help::refused(line).is_some());
    if !result.ok && !stop.requested() && moment(&result.log) {
        // Another program had a file open, such as a virus scanner, or needed all memory. Mostly that is
        // only for a moment, and the chapter is not compiled at the same time any more.
        std::thread::sleep(Duration::from_millis(400));
        if !known {
            folder.clear();
        }
        result = compile_once(folder, known, project, root, texbin, None, stop);
    }
    if !result.ok && !stop.requested() && result.passes > 0 {
        result.log.insert_str(0, &no_room(&folder.path).unwrap_or_default());
    }
    folder.finish_draft();
    if result.ok {
        folder.made_for = document;
    } else if folder.made_for.is_none() {
        folder.clear();
    }
    if !result.ok && folder.made_for.is_some() {
        // The notes are the old ones again.
        folder.save();
    }
    result.elapsed_ms = started.elapsed().as_millis();
    result
}

/// `known` means that the folder has the notes of a successful compilation.
fn compile_once(
    folder: &mut BuildFolder,
    known: bool,
    project: &Path,
    root: &Path,
    texbin: &Path,
    format: Option<&Path>,
    stop: &Stop,
) -> CompileResult {
    let out_dir = folder.path.clone();
    let out_dir = out_dir.as_path();
    let fail =
        |status: i32, log: String, passes: u32| CompileResult { ok: false, status, passes, log, pdf: None, sync: None, elapsed_ms: 0 };
    let Ok(root_rel) = root.strip_prefix(project) else {
        return fail(-2, t!("Root file is not inside the project folder.").into(), 0);
    };
    if !project.is_dir() {
        let log =
            own_line("LaTeX", t!("The project folder is not there any more. It was moved or renamed, or its drive is not connected."));
        return fail(-2, log, 0);
    }
    if let Some(name) = program_in(project) {
        let message = t!("The project folder contains the program {name}, which LaTeX could start by mistake. If you do not know where it comes from, delete it. Otherwise move it into a subfolder, then recompile.", name);
        let log = own_line("LaTeX", &message);
        return fail(-2, log, 0);
    }
    let root_rel = PathBuf::from(root_rel.to_string_lossy().replace('\\', "/"));
    if let Err(e) = fs::create_dir_all(out_dir) {
        return fail(-1, cannot_save(&e), 0);
    }
    // Mirror the project folder structure in the output directory so \include and
    // \includegraphics subfolders can write their auxiliary files.
    mirror_dirs(project, out_dir, Path::new(""), 0);
    // Outside the folder's notes, because it changes in every run.
    let log_path = out_dir.join("__run.log");
    let _ = fs::remove_file(out_dir.join(chapters::RECORD));
    let job = root_rel.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let bib_record = out_dir.join("__bib.log");
    let first = if known { notes(out_dir) } else { Notes::new() };
    let mut before = first.clone();
    let mut bib_input = folder.bibliography.clone();
    let mut passes = 0;
    let mut last_log = String::new();
    let mut last_status = -1;
    let mut early: Option<JoinHandle<Pictures>> = None;
    let mut success = false;
    let mut bib_log = known.then(|| read_lossy(&bib_record)).filter(|l| !l.is_empty()).map(|l| format!("\n--- bibliography ---\n{l}"));
    for pass in 1..=MAX_PASSES {
        passes = pass;
        let how = How { format, shared: folder.shared, partial: folder.partial && format.is_none() };
        let (code, log, timed_out) = run_xelatex(texbin, project, out_dir, &root_rel, &log_path, &how, stop);
        last_log = log;
        last_status = code.unwrap_or(-1);
        success = code == Some(0) && !timed_out;
        if !success {
            break;
        }
        let mut after = notes(out_dir);
        let input = bibliography_input(&after, project);
        let mut new_bibliography = false;
        if bib_input.as_ref() != Some(&input) {
            bib_input = Some(input);
            if let Some(log) = run_bibliography(texbin, project, out_dir, &job, stop) {
                if log.lines().any(|line| own_message(line).is_some()) {
                    // It did not run, so it has to next time.
                    bib_input = None;
                }
                bib_log = Some(log);
                let with_bibliography = notes(out_dir);
                new_bibliography = with_bibliography != after;
                after = with_bibliography;
            }
        }
        // The first run of all has nothing to compare with, so ask the log. Later, another run is
        // needed exactly if this one would read something else than the last one did.
        let changed = if before.is_empty() { needs_rerun(&last_log) } else { after != before };
        before = after;
        if !(changed || new_bibliography) {
            break;
        }
        if let Some(show) = folder.early.take().filter(|_| !known && !stop.requested()) {
            early = show_early(folder, texbin, project, &job, show);
        }
    }
    folder.early = None;
    folder.finish_draft();
    if let Some(early) = early {
        folder.pictures = early.join().unwrap_or_else(|_| Pictures::new(folder.path.with_extension("pictures")));
        folder.pictures.keep = folder.place.is_some();
    }
    if stop.requested() {
        last_log.push_str("\nCompilation stopped.\n");
        success = false;
    }
    if success {
        let _ = fs::remove_file(out_dir.join(format!("{job}.pdf")));
        let pictures = (!folder.plain_pictures).then_some(&mut folder.pictures);
        let made = write_pdf(texbin, project, out_dir, &job, pictures, 0);
        if made.is_err() {
            last_status = -1;
            success = false;
        }
        last_log.push_str(&made.unwrap_or_else(|reason| reason));
    }
    // Pages that exist although something is wrong. They do not have the final references.
    let partial = !success && folder.partial && !stop.requested() && last_log.contains("Output written on");
    let pages = (partial && write_pdf(texbin, project, out_dir, &job, (!folder.plain_pictures).then_some(&mut folder.pictures), 0).is_ok())
        .then(|| result_files(out_dir, &job, project))
        .flatten();
    if let Some(bib) = bib_log {
        last_log.push_str(&bib);
    }
    if !success && known {
        // The run stopped in the middle of writing them.
        for path in notes(out_dir).keys().filter(|p| !first.contains_key(*p)) {
            let _ = fs::remove_file(path);
        }
        for (path, bytes) in &first {
            let _ = fs::write(path, bytes);
        }
    }
    if !success {
        let (pdf, sync) = pages.map_or((None, None), |(pdf, sync)| (Some(pdf), sync));
        return CompileResult { pdf, sync, ..fail(last_status, last_log, passes) };
    }
    folder.bibliography = bib_input;
    folder.notes = before.into_keys().collect();
    match result_files(out_dir, &job, project) {
        Some((pdf, sync)) => CompileResult { ok: true, status: 0, passes, log: last_log, pdf: Some(pdf), sync, elapsed_ms: 0 },
        None => fail(-1, last_log + &own_line("", t!("The PDF is not complete. Try again.")), passes),
    }
}

/// Makes a PDF of the pages so far, while LaTeX goes on with the next run.
fn show_early(folder: &mut BuildFolder, texbin: &Path, project: &Path, job: &str, show: Early) -> Option<JoinHandle<Pictures>> {
    let own = folder.path.with_extension("early");
    fs::create_dir_all(&own).ok()?;
    for kind in ["xdv", "synctex"] {
        fs::copy(folder.path.join(format!("{job}.{kind}")), own.join(format!("{job}.{kind}"))).ok()?;
    }
    let (texbin, project, job, plain) = (texbin.to_owned(), project.to_owned(), job.to_owned(), folder.plain_pictures);
    let mut pictures = std::mem::take(&mut folder.pictures);
    Some(std::thread::spawn(move || {
        if write_pdf(&texbin, &project, &own, &job, (!plain).then_some(&mut pictures), 0).is_ok() {
            if let Some((pdf, sync)) = result_files(&own, &job, &project) {
                show(pdf, sync);
            }
        }
        let _ = fs::remove_dir_all(&own);
        pictures
    }))
}

/// The PDF, and what connects it to the source.
fn result_files(out_dir: &Path, job: &str, project: &Path) -> Option<(Vec<u8>, Option<SyncTex>)> {
    // XeTeX writes <job>.pdf to the top of the output folder even if the root is in a subfolder.
    let pdf = patiently(|| fs::read(out_dir.join(format!("{job}.pdf")))).ok()?;
    // Without room on the disk, the end is missing, and xdvipdfmx does not notice.
    pdf.trim_ascii_end().ends_with(b"%%EOF").then_some(())?;
    let data = fs::read(out_dir.join(format!("{job}.synctex"))).ok();
    Some((pdf, data.map(|data| SyncTex::parse(&String::from_utf8_lossy(&data), project))))
}
