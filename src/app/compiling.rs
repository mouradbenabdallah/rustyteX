// Starts compilations in the background, and shows what comes back.

use super::*;

pub const NO_TEX_HELP: &str = if cfg!(windows) {
    "Install rustyteX with its Windows installer, which includes TeX, or install MiKTeX or TeX Live."
} else {
    "Install it with: sudo dnf install texlive-xetex texlive-collection-latexrecommended"
};

/// What a compilation produced, what the user should know about it, and its PDF opened for the preview.
pub type Compiled = (CompileResult, Vec<help::Problem>, Option<Result<Document, String>>);

pub enum News {
    /// Pages to show until the complete document is ready, and how long they took if they are of
    /// the current text.
    Pages(Document, Option<SyncTex>, Option<Duration>),
    Done(Box<Compiled>),
}

/// While somebody writes without a break, the complete document is compiled at least so often.
pub const COMPLETE_EVERY: Duration = Duration::from_secs(60);

impl App {
    pub fn start_compile(&mut self, ctx: &egui::Context) {
        self.write_shared();
        if !self.save_active() {
            return;
        }
        // The user asked for it now, so show the result of the running compilation if it is one
        // of the current text.
        if self.compile_rx.is_some() && !self.outdated && !self.recompile {
            self.quiet = false;
            return;
        }
        self.compile(ctx, false);
    }

    /// Whether to give up the running compilation, because the text changed since it began. Only
    /// one that has just begun, and never two in a row, so there is a new PDF from time to time
    /// even if the user never stops typing.
    pub fn should_stop(&self) -> bool {
        if self.drafted.is_some() {
            return self.completed.elapsed() < COMPLETE_EVERY;
        }
        let elapsed = self.compile_started.map_or(Duration::ZERO, |t| t.elapsed());
        self.quiet && !self.stopped && elapsed < self.compile_took / 2
    }

    /// Compiles the saved files, in place of a compilation that is still running.
    pub fn compile(&mut self, ctx: &egui::Context, quiet: bool) {
        self.quiet = quiet;
        self.recompile = false;
        self.write_shared();
        if !self.save_active() {
            return;
        }
        let Some(project) = self.project.as_mut() else {
            return;
        };
        if project.stale {
            project.update_index();
        }
        let mut document = project.document();
        // Another program may have removed or added files.
        if !document.as_ref().is_some_and(|d| project.root.join(d).is_file()) {
            project.refresh();
            document = project.document();
        }
        let part = |name: &String| latex::documents(&project.index).is_empty() && project.index.contains_key(name);
        let problem = match &document {
            None => Some("No .tex file found in this project. Create main.tex first.".into()),
            Some(name) if part(name) => {
                let text = if project.active.as_ref() == Some(name) {
                    project.buffer.clone()
                } else {
                    read_text(&project.root.join(name)).unwrap_or_default()
                };
                Some(help::only_a_part(name, &text))
            }
            Some(_) => None,
        };
        project.last.clone_from(&document);
        let (Some(document), None) = (document, &problem) else {
            self.log = problem.as_ref().map_or(String::new(), |p| format!("{}\n{}", p.title, p.advice));
            self.errors = problem.into_iter().collect();
            self.show_log = true;
            self.bottom_tab = BottomTab::Problems;
            self.compile_msg = "Nothing to compile".into();
            return;
        };
        // TeX works in the folder of the document, because the names in it start there.
        let root_file = project.root.join(&document);
        let folder_name = latex::folder_of(&document).to_owned();
        let project_root = project.root.join(&folder_name);
        // TeX may have been installed since the app started.
        if self.texbin.is_none() {
            self.texbin = find_texbin();
            self.tex_version = ask_tex_version(self.texbin.clone());
        }
        let Some(texbin) = self.texbin.clone() else {
            let msg = format!("No TeX engine found. {NO_TEX_HELP}");
            self.errors = vec![msg.clone().into()];
            self.log = msg;
            self.show_log = true;
            self.bottom_tab = BottomTab::Problems;
            self.compile_msg = "No TeX engine".into();
            return;
        };

        // Keep the old problems while compiling in the background, so nothing flickers.
        if !self.quiet {
            self.errors.clear();
            self.compile_msg = "Compiling…".into();
        }
        self.stopped = self.compile_rx.is_some() && self.drafted.is_none();
        self.drafted = None;
        self.outdated = false;
        self.compile_stop.request();
        self.compile_stop = Default::default();
        let stop = self.compile_stop.clone();
        self.compiling_in.clone_from(&folder_name);
        let folder = self.build.clone();
        let shared = self.share.is_some();
        // While writing, the last good PDF is better than one with a mistake.
        let partial = !self.quiet || self.pdf.is_none();
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let began = Instant::now();
            let mut folder = folder.lock().unwrap_or_else(|e| e.into_inner());
            if stop.requested() {
                return;
            }
            folder.shared = shared;
            folder.partial = partial;
            let (news, ctx3) = (tx.clone(), ctx2.clone());
            let show = move |document, sync, took| {
                let _ = news.send(News::Pages(document, sync, took));
                ctx3.request_repaint();
            };
            if let Some((document, sync)) = folder.open(&project_root, &root_file) {
                show(document, Some(sync), None);
            }
            let files = chapters::files(&project_root);
            // The chapter that changed appears first. All pages are made at the same time.
            let chapter = show.clone();
            folder.begin_draft(&project_root, &root_file, &files, &texbin, &stop, move |document, sync| {
                chapter(document, Some(sync), Some(began.elapsed()));
            });
            folder.early = Some(Box::new(move |pdf, sync| {
                if let Ok(document) = Document::open(pdf) {
                    show(document, sync, None);
                }
            }));
            let mut result = compile_in(&mut folder, &project_root, &root_file, &texbin, &stop);
            let ok = result.ok;
            let main = root_file.strip_prefix(&project_root).unwrap_or(&root_file).to_string_lossy().replace('\\', "/");
            let found = help::problems(&result.log, &project_root, &main).into_iter().map(|p| p.placed_in(&folder_name)).collect();
            let document = result.pdf.take().map(Document::open);
            if let (true, Some(Ok(document))) = (ok, &document) {
                folder.remember(document.clone(), result.sync.as_ref(), files, result.elapsed_ms);
            }
            // What people wait for, from the start.
            result.elapsed_ms = began.elapsed().as_millis();
            let _ = tx.send(News::Done(Box::new((result, found, document))));
            ctx2.request_repaint();
            if ok {
                folder.prepare(&project_root, &root_file, &texbin, &stop);
            }
        });
        self.compile_rx = Some(rx);
        self.compile_started = Some(Instant::now());
    }

    pub fn poll_compile(&mut self, ctx: &egui::Context) {
        let (res, found, document) = match self.compile_rx.as_ref().map(Receiver::try_recv) {
            Some(Ok(News::Done(result))) => *result,
            Some(Ok(News::Pages(document, sync, took))) => {
                self.show_pdf(document, sync, ctx);
                self.drafted = took;
                if let Some(took) = took {
                    self.compile_msg = format!("Compiled in {:.1} s", took.as_secs_f32());
                }
                ctx.request_repaint();
                return;
            }
            // The thread failed. Without an answer, the button would stay disabled for good.
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                let log = "rustyteX could not finish the compilation. Try again.".to_owned();
                (
                    CompileResult { ok: false, status: -1, passes: 0, log: log.clone(), pdf: None, sync: None, elapsed_ms: 0 },
                    vec![log.into()],
                    None,
                )
            }
            _ => return,
        };
        self.compile_rx = None;
        let drafted = self.drafted.take();
        self.compile_took = self.compile_started.take().map_or(Duration::ZERO, |t| t.elapsed());
        self.log = res.log.clone();
        self.packages.look(&self.log);
        if res.ok {
            let had_errors = self.errors.iter().any(|p| !p.warning);
            self.errors = found;
            if self.errors.iter().any(|p| !p.warning) {
                // The pages are there, but something is missing on them, such as a damaged picture.
                if !self.quiet {
                    self.show_log = true;
                    self.bottom_tab = BottomTab::Problems;
                }
            } else if had_errors && self.bottom_tab == BottomTab::Problems && self.packages.missing.is_none() {
                self.show_log = false;
            }
            let seconds = res.elapsed_ms as f32 / 1000.0;
            // Says which one, if there are several documents.
            let several = self.project.as_ref().filter(|p| latex::documents(&p.index).len() > 1).and_then(|p| p.last.as_ref());
            let name = several.map_or(String::new(), |name| format!(" {name}"));
            self.compile_msg = match drafted {
                Some(chapter) => format!("Compiled{name} in {:.1} s (all pages: {seconds:.1} s)", chapter.as_secs_f32()),
                None => format!("Compiled{name} in {seconds:.1} s"),
            };
            self.completed = Instant::now();
            let shown =
                document.unwrap_or(Err("LaTeX finished, but there is no PDF.".to_owned())).map(|pdf| self.show_pdf(pdf, res.sync, ctx));
            if let Err(e) = shown {
                self.errors = vec![help::Problem {
                    advice: format!("{e} Recompile to make a new one."),
                    ..help::Problem::from("rustyteX cannot show the PDF")
                }];
                self.show_log = true;
                self.bottom_tab = BottomTab::Problems;
                self.compile_msg = "PDF preview failed".into();
            }
        } else {
            let mut errs = found;
            if errs.iter().all(|p| p.warning) {
                self.log.push_str(&format!("\nLaTeX ended with exit status {}.\n", res.status));
                let advice = "Undo your last change, or look at the end of the log.".to_owned();
                errs.push(help::Problem { advice, ..help::Problem::from("LaTeX stopped without saying why") });
            }
            self.errors = errs;
            if !self.quiet || self.packages.missing.is_some() {
                self.show_log = true;
                self.bottom_tab = BottomTab::Problems;
            }
            self.compile_msg = "Compilation failed".into();
            // The pages that worked. If they cannot be shown, the mistakes still are.
            if let Some(Ok(document)) = document {
                self.show_pdf(document, res.sync, ctx);
            }
        }
    }

    pub fn show_pdf(&mut self, document: Document, sync: Option<SyncTex>, ctx: &egui::Context) {
        self.pdf = Some(PdfState::new(document, self.pdf.as_ref(), ctx));
        self.sync = sync;
        self.sync_folder.clone_from(&self.compiling_in);
    }
}
