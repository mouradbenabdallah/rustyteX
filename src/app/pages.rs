// The PDF in the preview: which pages have pictures, the zoom, and the place of the reader.

use super::*;

pub const RENDER_DEBOUNCE: Duration = Duration::from_millis(90);

#[derive(Clone, Copy, PartialEq)]
pub enum Zoom {
    Fit,
    Custom(f32),
}

#[derive(Clone, Copy, PartialEq)]
pub struct PdfSelection {
    pub anchor: (usize, f32, f32),
    pub focus: (usize, f32, f32),
}

/// Page pictures that are not near the visible area are kept up to this many bytes.
pub const PICTURE_MEMORY: usize = 64 << 20;

pub struct PdfState {
    pub bytes: Arc<Vec<u8>>,
    pub pages: Vec<PageInfo>,
    /// See `Document`.
    pub looks: Vec<u64>,
    /// Open PDF for lazy text extraction.
    pub document: Option<Document>,
    /// Cached glyph positions per page.
    pub page_text: HashMap<usize, Vec<pdf::TextGlyph>>,
    /// Missing in tests without a real PDF.
    pub painter: Option<pdf::Painter>,
    /// Active drag selection in the PDF.
    pub selection: Option<PdfSelection>,
    /// Persistent highlight of the current editor selection.
    pub editor_highlight: Option<(usize, synctex::Area)>,
    pub last_editor_sel: Option<(String, usize, usize)>,
    /// Page at the reading position, shown in the toolbar.
    pub page: usize,
    pub zoom: Zoom,
    pub last_scale: f32,
    /// Rendered pages, with the pixel width they were rendered for.
    pub textures: HashMap<usize, (u32, egui::TextureHandle)>,
    /// Pages with a texture, the ones seen last at the end.
    pub seen: Vec<usize>,
    pub errors: HashMap<usize, (u32, String)>,
    /// When the scale last changed.
    pub scaled: Instant,
    pub offset: egui::Vec2,
    /// Whether the scale is moving towards the chosen zoom.
    pub zooming: bool,
    /// The point of the view that stays still while zooming.
    pub anchor: Option<egui::Vec2>,
    /// Place to scroll to on the next frame: a height in the page column, in PDF points, and
    /// how far down the view to put it (0 is the top, 1 the bottom).
    pub jump: Option<(f32, f32)>,
    /// Scroll animation: start offset, end offset and start time.
    pub glide: Option<(f32, f32, Instant)>,
    /// When each page image appeared, to fade it in.
    pub shown: HashMap<usize, Instant>,
    /// Images from before the last compilation, shown while the new ones fade in.
    pub previous: HashMap<usize, egui::TextureHandle>,
    /// Small pictures of all pages, also shown until the sharp ones are ready.
    pub thumbs: HashMap<usize, egui::TextureHandle>,
    /// Thumbnails that are up to date.
    pub thumbs_done: HashSet<usize>,
    /// Page the thumbnails last scrolled to.
    pub thumb_page: Option<usize>,
    /// Area to highlight, and since when.
    pub flash: Option<(usize, synctex::Area, Instant)>,
}

impl PdfState {
    /// Shows a document. If it replaces an older version, the reader's place stays.
    pub fn new(mut document: Document, old: Option<&PdfState>, ctx: &egui::Context) -> Self {
        let mut state = Self::with_pages(Vec::new(), std::mem::take(&mut document.pages));
        state.bytes = document.bytes.clone();
        state.looks = std::mem::take(&mut document.looks);
        state.document = Some(document.clone());
        if let Some(old) = old {
            state.keep_view_of(old);
        }
        let missing = (0..state.pages.len()).filter(|page| !state.thumbs_done.contains(page)).collect();
        state.painter = Some(pdf::Painter::new(&document, ctx, missing, state.page));
        state
    }

    pub fn with_pages(bytes: Vec<u8>, pages: Vec<PageInfo>) -> Self {
        Self {
            bytes: Arc::new(bytes),
            pages,
            looks: Vec::new(),
            document: None,
            page_text: HashMap::new(),
            painter: None,
            selection: None,
            editor_highlight: None,
            last_editor_sel: None,
            page: 0,
            zoom: Zoom::Fit,
            last_scale: 1.0,
            textures: HashMap::new(),
            seen: Vec::new(),
            errors: HashMap::new(),
            scaled: Instant::now(),
            offset: egui::Vec2::ZERO,
            zooming: false,
            anchor: None,
            jump: None,
            glide: None,
            shown: HashMap::new(),
            previous: HashMap::new(),
            thumbs: HashMap::new(),
            thumbs_done: HashSet::new(),
            thumb_page: None,
            flash: None,
        }
    }

    /// Keeps the reader's place when a document is compiled again.
    pub fn keep_view_of(&mut self, old: &PdfState) {
        self.zoom = old.zoom;
        self.last_scale = old.last_scale;
        self.offset = old.offset;
        self.zooming = old.zooming;
        self.anchor = old.anchor;
        self.glide = old.glide;
        self.jump = old.jump;
        self.thumb_page = old.thumb_page;
        self.page = old.page.min(self.pages.len() - 1);
        let exists = |page: &usize| *page < self.pages.len();
        let same = |page: usize| self.looks.get(page).is_some_and(|look| old.looks.get(page) == Some(look));
        self.thumbs = old.thumbs.iter().filter(|(page, _)| exists(page)).map(|(page, image)| (*page, image.clone())).collect();
        self.thumbs_done = old.thumbs_done.iter().copied().filter(|page| same(*page)).collect();
        // Show the old images until the new ones are ready. Width 0 marks them as outdated.
        let width = |page: usize, width: u32| if same(page) { width } else { 0 };
        self.textures = old
            .textures
            .iter()
            .filter(|(page, _)| exists(page))
            .map(|(page, (px, image))| (*page, (width(*page, *px), image.clone())))
            .collect();
        self.seen = old.seen.iter().copied().filter(exists).collect();
        self.shown = old.shown.clone();
        self.scaled = old.scaled;
        self.selection = old.selection;
    }

    pub fn text_in(&mut self, page: usize) -> &[pdf::TextGlyph] {
        if !self.page_text.contains_key(&page) {
            let glyphs = self.document.as_ref().map(|d| d.page_text(page)).unwrap_or_default();
            self.page_text.insert(page, glyphs);
        }
        self.page_text.get(&page).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn selected_glyphs_on(&mut self, page: usize) -> Vec<pdf::TextGlyph> {
        let Some(sel) = self.selection else {
            return Vec::new();
        };
        let (start, end) = ordered_sel(sel);
        if page < start.0 || page > end.0 {
            return Vec::new();
        }
        let glyphs = self.text_in(page).to_vec();
        let in_start = |g: &pdf::TextGlyph| {
            let cy = (g.top + g.bottom) * 0.5;
            let cx = (g.left + g.right) * 0.5;
            page > start.0 || cy > start.2 + 3.0 || (cy >= start.2 - 3.0 && cx >= start.1)
        };
        let in_end = |g: &pdf::TextGlyph| {
            let cy = (g.top + g.bottom) * 0.5;
            let cx = (g.left + g.right) * 0.5;
            page < end.0 || cy < end.2 - 3.0 || (cy <= end.2 + 3.0 && cx <= end.1)
        };
        glyphs.into_iter().filter(|g| in_start(g) && in_end(g)).collect()
    }

    pub fn selected_text(&mut self) -> String {
        let Some(sel) = self.selection else {
            return String::new();
        };
        let (start, end) = ordered_sel(sel);
        let mut out = String::new();
        for page in start.0..=end.0 {
            let glyphs = self.selected_glyphs_on(page);
            let mut prev: Option<pdf::TextGlyph> = None;
            for g in glyphs {
                if let Some(p) = &prev {
                    let line_h = (g.bottom - g.top).max(8.0);
                    if (g.top - p.top).abs() > line_h * 0.6 {
                        out.push('\n');
                    } else if g.left - p.right > line_h * 0.18 {
                        out.push(' ');
                    }
                }
                out.push_str(&g.text);
                prev = Some(g);
            }
            if page < end.0 && !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        }
        out
    }

    pub fn is_current(&self, (page, px): RenderKey) -> bool {
        if px == pdf::THUMB_PX {
            return self.thumbs_done.contains(&page);
        }
        self.textures.get(&page).is_some_and(|(w, _)| *w == px) || self.errors.get(&page).is_some_and(|(w, _)| *w == px)
    }

    /// Whether to wait with drawing, because the size of the page still changes.
    pub fn is_resizing(&self, page: usize) -> bool {
        self.zooming || self.scaled.elapsed() < RENDER_DEBOUNCE && self.textures.get(&page).is_some_and(|(w, _)| *w != 0)
    }

    /// Asks for pictures, most important first.
    pub fn ask(&self, wanted: Vec<RenderKey>) {
        if let Some(painter) = &self.painter {
            painter.ask(wanted, self.page);
        }
    }

    /// Picks up the pictures that were drawn in the background.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Some(((page, px), result)) = self.painter.as_ref().and_then(pdf::Painter::take) {
            let texture = result.map(|image| ctx.load_texture(format!("pdf-page-{page}-{px}"), image, egui::TextureOptions::LINEAR));
            match texture {
                Ok(texture) if px == pdf::THUMB_PX => {
                    self.thumbs.insert(page, texture);
                    self.thumbs_done.insert(page);
                }
                Ok(texture) => {
                    self.errors.remove(&page);
                    // The reader may have left the page meanwhile, so it is the first to go.
                    if !self.seen.contains(&page) {
                        self.seen.insert(0, page);
                    }
                    // Width 0 marks an image from before the last compilation: fade to the new one.
                    if let Some((0, old)) = self.textures.insert(page, (px, texture)) {
                        self.previous.insert(page, old);
                        self.shown.insert(page, Instant::now());
                    }
                }
                Err(_) if px == pdf::THUMB_PX => {
                    self.thumbs_done.insert(page);
                }
                Err(e) => {
                    self.errors.insert(page, (px, e));
                }
            }
        }
    }

    /// Forgets the pictures that were not seen for the longest time. The `near` ones stay.
    pub fn forget_pictures(&mut self, near: std::ops::RangeInclusive<usize>) {
        self.previous.retain(|page, _| near.contains(page));
        let textures = &self.textures;
        self.seen.retain(|page| !near.contains(page) && textures.contains_key(page));
        let mut free = PICTURE_MEMORY;
        let first = self.seen.iter().rposition(|page| {
            let size = textures[page].1.byte_size();
            free = free.saturating_sub(size);
            free == 0
        });
        for page in self.seen.drain(..first.map_or(0, |i| i + 1)) {
            self.textures.remove(&page);
            self.shown.remove(&page);
        }
        self.seen.extend(near.filter(|page| self.textures.contains_key(page)));
    }
}

/// Space around pages, in PDF points. It scales with the zoom like the pages do.
pub const PAGE_GAP: f32 = 12.0;

/// The top of every page in a continuous column, and the column's height, in PDF points.
pub fn page_column(pages: &[PageInfo]) -> (Vec<f32>, f32) {
    let mut y = PAGE_GAP;
    let tops = pages
        .iter()
        .map(|p| {
            let top = y;
            y += p.height + PAGE_GAP;
            top
        })
        .collect();
    (tops, y)
}

/// Pixel width to render a page at, in steps so that small size changes reuse the image.
pub fn render_width(info: PageInfo, scale: f32, pixels_per_point: f32) -> u32 {
    let px = ((info.width * scale * pixels_per_point).round() as u32).clamp(160, 2600);
    let max_for_height = (2900.0 * info.width / info.height) as u32;
    px.min(max_for_height.max(160)).div_ceil(16) * 16
}

pub fn ordered_sel(sel: PdfSelection) -> ((usize, f32, f32), (usize, f32, f32)) {
    let (a, b) = (sel.anchor, sel.focus);
    let after = a.0 > b.0 || (a.0 == b.0 && (a.2 > b.2 + 3.0 || ((a.2 - b.2).abs() <= 3.0 && a.1 > b.1)));
    if after {
        (b, a)
    } else {
        (a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_form_one_column() {
        let a4 = PageInfo { width: 595.0, height: 842.0 };
        let slide = PageInfo { width: 400.0, height: 300.0 };
        let (tops, height) = page_column(&[a4, slide, a4]);
        assert_eq!(tops, [12.0, 866.0, 1178.0]);
        assert_eq!(height, 2032.0);
    }

    /// Waits until the background threads have drawn everything.
    fn finish(pdf: &mut PdfState, ctx: &egui::Context, done: impl Fn(&PdfState) -> bool) {
        let start = Instant::now();
        while !done(pdf) && start.elapsed() < Duration::from_secs(20) {
            pdf.poll(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(done(pdf), "timed out");
    }

    #[test]
    fn compiling_again_draws_only_changed_pages() {
        let ctx = egui::Context::default();
        let open = |texts: &[&str]| Document::open(pdf::tests::sample(texts, "ABCDEF")).unwrap();
        let mut old = PdfState::new(open(&["one", "two", "three"]), None, &ctx);
        old.ask((0..3).map(|page| (page, 320)).collect());
        finish(&mut old, &ctx, |p| p.textures.len() == 3 && p.thumbs_done.len() == 3);
        let mut new = PdfState::new(open(&["one", "2"]), Some(&old), &ctx);
        assert!(new.is_current((0, 320)) && new.is_current((0, pdf::THUMB_PX)));
        assert!(!new.is_current((1, 320)) && !new.is_current((1, pdf::THUMB_PX)));
        assert!(new.textures.len() == 2 && new.thumbs.len() == 2, "old pictures stay until the new ones are ready");
        new.ask(vec![(1, 320)]);
        finish(&mut new, &ctx, |p| p.is_current((1, 320)) && p.thumbs_done.len() == 2);
        assert!(new.previous.contains_key(&1), "the change should fade in");
    }

    #[test]
    fn pictures_of_distant_pages_are_forgotten_when_there_are_many() {
        let ctx = egui::Context::default();
        let texts: Vec<String> = (0..12).map(|i| i.to_string()).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let mut pdf = PdfState::new(Document::open(pdf::tests::sample(&texts, "ABCDEF")).unwrap(), None, &ctx);
        // They arrive although no page was looked at.
        pdf.ask((0..12).map(|page| (page, 1200)).collect());
        finish(&mut pdf, &ctx, |p| p.textures.len() == 12);
        // About 13 MB each.
        for page in 0..12 {
            let size = [1600, 2000];
            pdf.textures
                .insert(page, (1200, ctx.load_texture("page", egui::ColorImage::filled(size, egui::Color32::WHITE), Default::default())));
        }
        pdf.forget_pictures(5..=6);
        let bytes: usize = pdf.textures.values().map(|(_, t)| t.byte_size()).sum();
        assert!(pdf.textures.contains_key(&5) && pdf.textures.contains_key(&6));
        assert!(bytes <= PICTURE_MEMORY + 2 * 1600 * 2000 * 4, "{bytes}");
        assert!(pdf.textures.len() > 4, "some are kept for going back");
    }
}
