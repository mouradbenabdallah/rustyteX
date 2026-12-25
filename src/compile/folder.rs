// The folder in which a document is compiled. What LaTeX leaves there makes the next time faster.

use super::*;

pub fn mirror_dirs(project: &Path, out_dir: &Path, rel: &Path, depth: usize) {
    if depth > 12 {
        return;
    }
    let dir = if rel.as_os_str().is_empty() { project.to_path_buf() } else { project.join(rel) };
    let Ok(rd) = fs::read_dir(&dir) else {
        return;
    };
    for entry in rd.filter_map(|e| e.ok()) {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !is_dir || name_str.starts_with('.') || matches!(name_str.as_ref(), "node_modules" | "target" | "__pycache__") {
            continue;
        }
        let child_rel = rel.join(&name);
        let _ = fs::create_dir_all(out_dir.join(&child_rel));
        mirror_dirs(project, out_dir, &child_rel, depth + 1);
    }
}

/// A folder for the output of one document. While the app is open it is used again, so LaTeX finds
/// its references and table of contents from last time and usually needs a single run.
pub struct BuildFolder {
    pub path: PathBuf,
    /// The document that the folder is for.
    pub document: Option<(PathBuf, PathBuf)>,
    /// What the last successful compilation was made for.
    pub made_for: Option<(PathBuf, PathBuf)>,
    /// The files that LaTeX left there for its next run.
    pub notes: Vec<PathBuf>,
    /// What the bibliography in the folder was made from.
    pub bibliography: Option<Vec<u8>>,
    /// Pictures of all documents, also after a failed compilation.
    pub pictures: crate::pictures::Pictures,
    /// Leaves the pictures to xdvipdfmx.
    pub plain_pictures: bool,
    /// Others can change the document from their computers. With the helper programs that TeX may
    /// start, they could copy private files into the project, which are then sent to them.
    pub shared: bool,
    /// After a mistake, make a PDF of the rest of the document.
    pub partial: bool,
    /// Lets XeTeX start after the preamble.
    pub preamble: Option<Preamble>,
    /// The last complete document, for compiling only a chapter of it.
    pub base: Option<Arc<Base>>,
    /// The chapter that is compiled while the complete document is, too.
    pub drafting: Option<JoinHandle<Drafted>>,
    /// Drafts did not work for this document.
    pub no_drafts: bool,
    /// How often a draft failed that the complete document did not agree with.
    pub failed_drafts: (bool, u32),
    /// Where the folders of all documents are, if they are kept.
    pub home: Option<PathBuf>,
    pub place: Option<Place>,
    /// Gets the pages of the first of several runs, which do not have all numbers yet.
    pub early: Option<Early>,
}

pub type Early = Box<dyn FnOnce(Vec<u8>, Option<SyncTex>) + Send>;

/// What comes back from the thread that compiled a chapter. The pictures were lent to it.
pub struct Drafted {
    pub pictures: Pictures,
    pub end: DraftEnd,
}

pub enum DraftEnd {
    Shown,
    Stopped,
    Failed,
    /// Something in the other chapters changes how this one looks.
    Unusable,
}

/// Next to the folder of the last compilation: what the last successful one made.
pub const LAST: [&str; 3] = ["last.pdf", "last.synctex", "last.parts"];

impl BuildFolder {
    pub fn new() -> Self {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let name = format!("rustytex-build-{}-{count}-{stamp}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let pictures = crate::pictures::Pictures::new(path.with_extension("pictures"));
        Self {
            path,
            document: None,
            made_for: None,
            notes: Vec::new(),
            bibliography: None,
            pictures,
            plain_pictures: false,
            shared: false,
            partial: false,
            preamble: None,
            base: None,
            drafting: None,
            no_drafts: false,
            failed_drafts: (false, 0),
            home: None,
            place: None,
            early: None,
        }
    }

    /// Keeps the results for the next start of the program.
    pub fn lasting(home: PathBuf) -> Self {
        let mut new = Self::new();
        new.home = Some(home);
        new
    }

    /// Goes to the folder of a document. Returns its pages from the last time.
    pub fn open(&mut self, project: &Path, root: &Path) -> Option<(Document, SyncTex)> {
        let document = Some((project.to_owned(), root.to_owned()));
        if self.document == document {
            return None;
        }
        let Some(home) = self.home.clone() else {
            self.clear();
            self.document = document;
            return None;
        };
        // Everything about the document before is forgotten, but its files stay.
        let mut new = Self::lasting(home);
        (new.shared, new.partial, new.plain_pictures) = (self.shared, self.partial, self.plain_pictures);
        new.early = self.early.take();
        new.document = document;
        // Before the new place is taken, which can be the same.
        *self = new;
        self.place = Place::of(self.home.as_ref()?, project, root);
        let place = self.place.as_ref()?;
        self.path = place.folder.join("out");
        self.pictures = Pictures::new(self.path.with_extension("pictures"));
        self.pictures.keep = true;
        let rows = place.load(project, root);
        if rows.as_ref().and_then(|rows| self.restore(rows, project)).is_none() {
            // Nothing there, or something from another version.
            self.clear();
            let _ = fs::remove_dir_all(self.path.with_extension("pictures"));
            return None;
        }
        self.made_for = self.document.clone();
        self.base.as_ref().map(|b| (b.document.clone(), SyncTex::clone(&b.sync)))
    }

    pub fn save(&self) {
        let (Some(place), Some((project, root))) = (&self.place, &self.made_for) else {
            return;
        };
        let mut rows = self.pictures.rows();
        let notes = self.notes.iter().filter_map(|path| Some(path.strip_prefix(&self.path).ok()?.to_string_lossy().into_owned()));
        rows.extend(notes.map(|name| vec!["note".to_owned(), name]));
        if let Some(base) = &self.base {
            rows.push(vec!["took".to_owned(), base.took.to_string()]);
            for (file, stamp) in &base.files {
                let [len, time] = kept::stamp(Some(*stamp));
                rows.push(vec!["file".to_owned(), file.clone(), len, time]);
            }
        }
        rows.extend(self.preamble.iter().flat_map(Preamble::rows));
        place.save(project, root, rows);
    }

    pub fn restore(&mut self, rows: &[Row], project: &Path) -> Option<()> {
        let mut files = chapters::Files::new();
        let mut took = 0;
        for row in rows {
            match row.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                ["took", ms] => took = ms.parse().ok()?,
                ["note", name] => self.notes.push(self.path.join(name)),
                ["file", name, len, time] => {
                    files.insert(name.to_owned(), kept::read_stamp(len, time)?);
                }
                ref row => self.pictures.restore(row),
            }
        }
        self.preamble = Preamble::restore(rows, &self.preamble_folder());
        let [pdf, sync, record] = LAST.map(|name| self.path.with_file_name(name));
        let document = Document::open(fs::read(pdf).ok()?).ok()?;
        let sync = SyncTex::parse(&String::from_utf8_lossy(&fs::read(sync).ok()?), project);
        self.base = Some(Arc::new(Base { document, sync: Arc::new(sync), files, record: fs::read_to_string(record).ok(), took }));
        self.bibliography = fs::read(self.path.with_file_name("last.bib")).ok();
        Some(())
    }

    /// Windows and other programs delete old files in the folders for temporary files. Without all of
    /// its notes, LaTeX would leave out parts of the document, such as the bibliography.
    pub fn is_whole(&self) -> bool {
        self.notes.iter().all(|path| path.is_file())
    }

    pub fn clear(&mut self) {
        if let Some(place) = &self.place {
            place.forget();
        }
        let _ = fs::remove_dir_all(&self.path);
        let _ = fs::remove_dir_all(self.preamble_folder());
        let _ = fs::remove_dir_all(chapters::folder(&self.path));
        self.base = None;
        self.no_drafts = false;
        self.made_for = None;
        self.notes.clear();
        self.bibliography = None;
        self.preamble = None;
    }

    pub fn preamble_folder(&self) -> PathBuf {
        self.path.with_extension("preamble")
    }

    /// Makes the next compilations of the same document faster. Takes about as long as compiling.
    pub fn prepare(&mut self, project: &Path, root: &Path, texbin: &Path, stop: &Stop) {
        if self.made_for.as_ref().is_some_and(|(p, r)| p == project && r == root) && self.is_whole() {
            self.preamble = Preamble::prepare(self.preamble.take(), &self.preamble_folder(), &self.path, project, root, texbin, stop);
            let usable = self.preamble.as_ref().is_some_and(|p| p.format(project, root, texbin).is_some());
            if let Some(base) = self.base.as_mut().and_then(Arc::get_mut).filter(|b| usable && b.record.is_none()) {
                // The run that checked the saved preamble gave the same pages.
                base.record = fs::read_to_string(self.path.with_extension("preamble").join(chapters::RECORD)).ok();
                self.keep_record();
            }
            self.save();
        }
    }

    /// Keeps the pages of a complete compilation. `files` are from before it began.
    pub fn remember(&mut self, document: Document, sync: Option<&SyncTex>, files: chapters::Files, took: u128) {
        let record = fs::read_to_string(self.path.join(chapters::RECORD)).ok();
        if self.failed_drafts.0 {
            // The draft failed although there is no mistake. Twice is not by chance.
            self.failed_drafts = (false, self.failed_drafts.1 + 1);
            self.no_drafts |= self.failed_drafts.1 > 1;
        }
        self.base = sync.map(|sync| Arc::new(Base { document, sync: Arc::new(sync.clone()), files, record, took }));
        let (Some(place), Some(_), Some((_, root))) = (&self.place, &self.base, &self.made_for) else {
            return;
        };
        place.forget();
        let job = root.file_stem().unwrap_or_default().to_string_lossy();
        // They were just made, and moving them takes no time, however long the document is.
        let take = |kind: &str, name: &str| {
            let (from, to) = (self.path.join(format!("{job}.{kind}")), self.path.with_file_name(name));
            fs::rename(&from, &to).or_else(|_| fs::copy(&from, &to).map(|_| ()))
        };
        let bibliography = self.bibliography.as_deref().unwrap_or_default();
        let written = take("pdf", LAST[0])
            .and_then(|()| take("synctex", LAST[1]))
            .and_then(|()| fs::write(self.path.with_file_name("last.bib"), bibliography));
        self.keep_record();
        if written.is_ok() {
            self.save();
        }
    }

    pub fn keep_record(&self) {
        let record = self.base.as_ref().and_then(|b| b.record.as_ref()).filter(|_| self.place.is_some());
        let path = self.path.with_file_name(LAST[2]);
        let _ = match record {
            Some(record) => fs::write(path, record),
            None => fs::remove_file(path),
        };
    }

    /// Compiles only the chapter that changed, in the background, and shows the document with it.
    /// None if that is not possible, or not worth it. The complete document can be compiled at the
    /// same time. `files` are those of the project as they are now.
    pub fn begin_draft(
        &mut self,
        project: &Path,
        root: &Path,
        files: &chapters::Files,
        texbin: &Path,
        stop: &Stop,
        show: impl FnOnce(Document, SyncTex) + Send + 'static,
    ) -> Option<()> {
        const FAST: u128 = 500;
        if self.no_drafts
            || !self.is_whole()
            || self.made_for.as_ref() != Some(&(project.to_owned(), root.to_owned()))
            || program_in(project).is_some()
        {
            return None;
        }
        let base = self.base.clone().filter(|b| b.took > FAST)?;
        let plan = base.plan(files)?;
        let format = self.preamble.as_ref()?.format(project, root, texbin)?;
        let folder = chapters::folder(&self.path);
        fs::create_dir_all(&folder).ok()?;
        mirror_dirs(project, &folder, Path::new(""), 0);
        crate::preamble::copy_notes(&folder, &self.path)?;
        fs::write(folder.join(chapters::DRAFT), &plan.code).ok()?;
        let job = root.file_stem()?.to_string_lossy().into_owned();
        let relative = PathBuf::from(root.strip_prefix(project).ok()?.to_string_lossy().replace('\\', "/"));
        let (project, texbin, stop) = (project.to_owned(), texbin.to_owned(), stop.clone());
        let (shared, plain) = (self.shared, self.plain_pictures);
        let mut pictures = std::mem::take(&mut self.pictures);
        let work = move |pictures: &mut Pictures| {
            let how = How { format: Some(&format), shared, partial: false };
            let (code, _, _) = run_xelatex(&texbin, &project, &folder, &relative, &folder.join("__run.log"), &how, &stop);
            if stop.requested() {
                return Err(DraftEnd::Stopped);
            }
            if code != Some(0) {
                return Err(DraftEnd::Failed);
            }
            let record = fs::read_to_string(folder.join(chapters::RECORD)).map_err(|_| DraftEnd::Stopped)?;
            let skipped = plan.skipped(&record).ok_or(DraftEnd::Unusable)?;
            let made = write_pdf(&texbin, &project, &folder, &job, (!plain).then_some(pictures), skipped).ok();
            let pages =
                made.and_then(|_| result_files(&folder, &job, &project)).and_then(|(pdf, sync)| Some((Document::open(pdf).ok()?, sync)));
            let (pages, sync) = pages.ok_or(DraftEnd::Stopped)?;
            Ok(base.with(&plan, pages, sync, skipped))
        };
        self.drafting = Some(std::thread::spawn(move || {
            let end = match work(&mut pictures) {
                Ok((document, sync)) => {
                    show(document, sync);
                    DraftEnd::Shown
                }
                Err(end) => end,
            };
            Drafted { pictures, end }
        }));
        Some(())
    }

    /// Waits for the chapter, which takes less time than the document, and takes the pictures back.
    pub fn finish_draft(&mut self) {
        let Some(drafting) = self.drafting.take() else {
            return;
        };
        match drafting.join() {
            Ok(Drafted { pictures, end }) => {
                self.pictures = pictures;
                self.failed_drafts.0 = matches!(end, DraftEnd::Failed);
                self.no_drafts |= matches!(end, DraftEnd::Unusable);
            }
            Err(_) => {
                self.pictures = Pictures::new(self.path.with_extension("pictures"));
                self.pictures.keep = self.place.is_some();
                self.no_drafts = true;
            }
        }
    }

    /// The document with only the changed chapter compiled again.
    #[cfg(test)]
    pub fn draft(&mut self, project: &Path, root: &Path, texbin: &Path, stop: &Stop) -> Option<(Document, SyncTex)> {
        let (to, from) = std::sync::mpsc::channel();
        self.begin_draft(project, root, &chapters::files(project), texbin, stop, move |document, sync| {
            let _ = to.send((document, sync));
        })?;
        self.finish_draft();
        from.try_recv().ok()
    }
}

impl Drop for BuildFolder {
    fn drop(&mut self) {
        if self.place.is_none() {
            self.clear();
        }
    }
}
