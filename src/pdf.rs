// PDF page inspection and rasterization with hayro (pure Rust, CPU only).

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use eframe::egui;
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    interpret_page, ClipPath, Context, Device, DrawMode, DrawProps, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask,
};
use hayro::hayro_syntax::object::{Dict, MaybeRef, Object, ObjectIdentifier};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{BezPath, Rect};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::Pixmap;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};

use crate::store::guarded;

#[derive(Clone, Debug)]
pub struct TextGlyph {
    pub text: String,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy)]
pub struct PageInfo {
    pub width: f32,
    pub height: f32,
}

pub struct RenderedPage {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

/// An open PDF, or the pages of several in one row.
#[derive(Clone)]
pub struct Document {
    pub bytes: Arc<Vec<u8>>,
    pub pages: Vec<PageInfo>,
    /// One number per page. It stays the same as long as the page looks the same.
    pub looks: Vec<u64>,
    /// The files that the pages are in.
    pdfs: Vec<Arc<Pdf>>,
    /// The file of every page, and its place there.
    places: Vec<(usize, usize)>,
}

impl Document {
    pub fn open(bytes: Vec<u8>) -> Result<Self, String> {
        guarded(|| Self::read(bytes))
    }

    fn read(bytes: Vec<u8>) -> Result<Self, String> {
        let bytes = Arc::new(bytes);
        let pdf = Pdf::new(bytes.clone()).map_err(|_| t!("The PDF is damaged."))?;
        let size = |p: &Page| {
            let (w, h) = p.render_dimensions();
            PageInfo { width: w.max(1.0), height: h.max(1.0) }
        };
        let pages: Vec<PageInfo> = pdf.pages().iter().map(size).collect();
        if pages.is_empty() {
            return Err(t!("The PDF has no pages.").into());
        }
        let mut known = HashMap::new();
        let looks = pdf.pages().iter().map(|p| look(p, &mut known)).collect();
        let places = (0..pages.len()).map(|page| (0, page)).collect();
        Ok(Self { bytes, pages, looks, pdfs: vec![Arc::new(pdf)], places })
    }

    #[cfg(test)]
    pub fn image(&self, page: usize, width: u32) -> Option<Vec<u8>> {
        let (file, page) = *self.places.get(page)?;
        Some(draw(self.pdfs[file].pages().get(page)?, &RenderCache::new(), width).data_as_u8_slice().to_vec())
    }

    /// This, but with the pages of another document in place of `old`. The bytes stay the same.
    pub fn with_pages(&self, old: &Range<usize>, new: Document) -> Self {
        let mut out = self.clone();
        let before = out.pdfs.len();
        out.pages.splice(old.clone(), new.pages);
        out.looks.splice(old.clone(), new.looks);
        out.places.splice(old.clone(), new.places.into_iter().map(|(pdf, page)| (pdf + before, page)));
        out.pdfs.extend(new.pdfs);
        out
    }

    /// Extracts positioned Unicode glyphs on `page` in PDF points (origin at top-left).
    pub fn page_text(&self, page: usize) -> Vec<TextGlyph> {
        let Some(&(file, index)) = self.places.get(page) else {
            return Vec::new();
        };
        let Some(page) = self.pdfs[file].pages().get(index) else {
            return Vec::new();
        };
        catch_unwind(AssertUnwindSafe(|| extract_text(page))).unwrap_or_default()
    }
}

struct TextCollector {
    glyphs: Vec<TextGlyph>,
}

impl<'a> Device<'a> for TextCollector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: hayro::hayro_interpret::BlendMode, _: bool, _: bool) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
    fn draw_image(&mut self, _: hayro::hayro_interpret::Image<'a, '_>, _: ImageDrawProps<'_>) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, _: &DrawMode) {
        for pg in run.glyphs() {
            let Some(unicode) = pg.as_unicode() else {
                continue;
            };
            let text = match unicode {
                BfString::Char(c) => c.to_string(),
                BfString::String(s) => s,
            };
            if text.is_empty() {
                continue;
            }
            let full = props.transform * pg.transform();
            let [a, b, c, d, tx, ty] = full.as_coeffs();
            let h = (c * c + d * d).sqrt().max(6.0) as f32;
            let w = (a * a + b * b).sqrt().max(4.0) as f32 * 0.55;
            let left = tx as f32;
            let bottom = ty as f32 + h * 0.22;
            let top = ty as f32 - h * 0.85;
            self.glyphs.push(TextGlyph { text, left, top, right: left + w, bottom });
        }
    }
}

fn extract_text(page: &Page<'_>) -> Vec<TextGlyph> {
    let (w, h) = page.render_dimensions();
    let target = Rect::new(0.0, 0.0, w as f64, h as f64);
    let cache = InterpreterCache::new();
    let mut state = Context::new(page.initial_transform(true).to_kurbo(), target, &cache, page.xref(), InterpreterSettings::default());
    let mut device = TextCollector { glyphs: Vec::new() };
    interpret_page(page, &mut state, &mut device);
    // Refine right edges when consecutive glyphs sit on the same baseline.
    for i in 0..device.glyphs.len().saturating_sub(1) {
        let next = device.glyphs[i + 1].clone();
        let cur = &mut device.glyphs[i];
        if (cur.top - next.top).abs() < 3.0 && next.left > cur.left && next.left - cur.left < (cur.bottom - cur.top) * 1.5 {
            cur.right = next.left.max(cur.left + 1.0);
        }
    }
    device.glyphs
}

/// Sums up everything that is drawn on a page: its text and lines, pictures and fonts.
fn look(page: &Page, known: &mut HashMap<ObjectIdentifier, u64>) -> u64 {
    let mut hash = DefaultHasher::new();
    let (width, height) = page.render_dimensions();
    (width.to_bits(), height.to_bits()).hash(&mut hash);
    let r = page.resources();
    for part in [&r.ext_g_states, &r.fonts, &r.color_spaces, &r.x_objects, &r.patterns, &r.shadings] {
        add_dict(part, page, known, &mut hash, 0);
    }
    for (name, value) in page.raw().entries() {
        match name.as_ref() {
            b"Contents" | b"Rotate" | b"MediaBox" | b"CropBox" => add(value, page, known, &mut hash, 0),
            // Links are not drawn, but their targets change all the time.
            b"Annots" => {
                let Some(list) = page.raw().get::<hayro::hayro_syntax::object::Array>("Annots") else { continue };
                for note in list.filter_iter::<Dict>().filter(|note| note.contains_key("AP")) {
                    add_dict(&note, page, known, &mut hash, 0);
                }
            }
            _ => {}
        }
    }
    hash.finish()
}

fn add_dict(dict: &Dict, page: &Page, known: &mut HashMap<ObjectIdentifier, u64>, hash: &mut DefaultHasher, depth: usize) {
    for (name, value) in dict.entries() {
        match name.as_ref() {
            // The embedded part of a font grows with every new letter in the document. That does
            // not change the letters that were there before, so the name of the font is enough.
            b"FontFile" | b"FontFile2" | b"FontFile3" | b"CIDSet" | b"CharSet" | b"CIDToGIDMap" | b"ToUnicode" | b"W" | b"Widths"
            | b"FirstChar" | b"LastChar" => continue,
            b"Parent" | b"P" | b"StructParent" | b"StructParents" => continue,
            b"BaseFont" | b"FontName" => {
                if let MaybeRef::NotRef(Object::Name(font)) = &value {
                    // Without the random letters of "ABCDEF+Times".
                    let font: &[u8] = font.as_ref();
                    font.get(7..).filter(|_| font[6] == b'+').unwrap_or(font).hash(hash);
                    continue;
                }
            }
            _ => {}
        }
        name.as_ref().hash(hash);
        add(value, page, known, hash, depth);
    }
}

fn add(value: MaybeRef<Object>, page: &Page, known: &mut HashMap<ObjectIdentifier, u64>, hash: &mut DefaultHasher, depth: usize) {
    if depth > 30 {
        return;
    }
    let object = match value {
        MaybeRef::NotRef(object) => object,
        MaybeRef::Ref(id) => {
            let id = ObjectIdentifier::from(id);
            if !known.contains_key(&id) {
                // Objects can contain each other.
                known.insert(id, 0);
                let mut own = DefaultHasher::new();
                if let Some(object) = page.xref().get::<Object>(id) {
                    add(MaybeRef::NotRef(object), page, known, &mut own, depth + 1);
                }
                known.insert(id, own.finish());
            }
            known[&id].hash(hash);
            return;
        }
    };
    match object {
        Object::Null(_) => 0.hash(hash),
        Object::Boolean(b) => b.hash(hash),
        Object::Number(n) => n.as_f64().to_bits().hash(hash),
        Object::String(s) => s.as_ref().hash(hash),
        Object::Name(n) => n.as_ref().hash(hash),
        Object::Array(a) => a.raw_iter().for_each(|item| add(item, page, known, hash, depth + 1)),
        Object::Dict(d) => add_dict(&d, page, known, hash, depth + 1),
        Object::Stream(s) => {
            add_dict(s.dict(), page, known, hash, depth + 1);
            s.raw_data().hash(hash);
        }
    }
}

/// A page and the pixel width to draw it at.
pub type RenderKey = (usize, u32);
/// Pixel width of the small pictures. Pages are rendered in multiples of 16 from 160 on, so this
/// never clashes.
pub const THUMB_PX: u32 = 144;
/// More small pictures than this are only drawn when somebody looks at them.
const MOST_THUMBS: usize = 500;

/// Draws the pages of one document in the background. The threads keep the document open, which
/// saves reading its fonts for every page, and end when this is dropped.
pub struct Painter {
    shared: Arc<(Mutex<Work>, Condvar)>,
    done: Receiver<(RenderKey, Result<egui::ColorImage, String>)>,
}

#[derive(Default)]
struct Work {
    closed: bool,
    /// What is needed now, most important first.
    wanted: Vec<RenderKey>,
    /// Being drawn, or drawn and not yet picked up.
    taken: HashSet<RenderKey>,
    /// Pages that need a small picture when there is nothing else to do.
    later: Vec<usize>,
    /// A thread is drawing one of those. The others stay free for the reader.
    busy_later: bool,
    /// The page being read.
    page: usize,
}

impl Work {
    fn next(&mut self) -> Option<(RenderKey, bool)> {
        if !self.wanted.is_empty() {
            let key = self.wanted.remove(0);
            if key.1 == THUMB_PX {
                self.later.retain(|page| *page != key.0);
            }
            self.taken.insert(key);
            return Some((key, false));
        }
        if self.busy_later {
            return None;
        }
        let nearest = (0..self.later.len()).min_by_key(|i| self.later[*i].abs_diff(self.page))?;
        let key = (self.later.swap_remove(nearest), THUMB_PX);
        self.busy_later = true;
        self.taken.insert(key);
        Some((key, true))
    }
}

fn lock(work: &Mutex<Work>) -> MutexGuard<'_, Work> {
    work.lock().unwrap_or_else(|e| e.into_inner())
}

impl Painter {
    /// `later` are the pages without an up-to-date small picture.
    pub fn new(document: &Document, ctx: &egui::Context, mut later: Vec<usize>, page: usize) -> Self {
        later.sort_by_key(|p| p.abs_diff(page));
        later.truncate(MOST_THUMBS);
        let shared = Arc::new((Mutex::new(Work { later, page, ..Default::default() }), Condvar::new()));
        let (send, done) = mpsc::channel();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 3);
        for _ in 0..threads {
            let (shared, send, ctx) = (shared.clone(), send.clone(), ctx.clone());
            let (pdfs, places) = (document.pdfs.clone(), document.places.clone());
            std::thread::spawn(move || {
                // Different files have different fonts under the same number.
                let empty = || pdfs.iter().map(|_| RenderCache::new()).collect::<Vec<_>>();
                let mut caches = empty();
                let mut drawn = 0;
                loop {
                    let mut work = lock(&shared.0);
                    let (key, quiet) = loop {
                        if work.closed {
                            return;
                        }
                        match work.next() {
                            Some(next) => break next,
                            None => work = shared.1.wait(work).unwrap_or_else(|e| e.into_inner()),
                        }
                    };
                    drop(work);
                    // The cache keeps letters in every size that was drawn, so empty it sometimes.
                    drawn += 1;
                    if drawn % 200 == 0 {
                        caches = empty();
                    }
                    // A page that hayro cannot handle must not stop the others.
                    let image = catch_unwind(AssertUnwindSafe(|| {
                        let (file, page) = *places.get(key.0).ok_or(t!("Page out of range."))?;
                        let page = pdfs[file].pages().get(page).ok_or(t!("Page out of range."))?;
                        picture(&draw(page, &caches[file], key.1))
                    }))
                    .unwrap_or_else(|_| {
                        caches = empty();
                        Err(t!("The drawing failed.").into())
                    });
                    if send.send((key, image)).is_err() {
                        return;
                    }
                    if quiet {
                        lock(&shared.0).busy_later = false;
                        // Nobody waits for these, so show several at once.
                        ctx.request_repaint_after(Duration::from_millis(400));
                    } else {
                        ctx.request_repaint();
                    }
                }
            });
        }
        Self { shared, done }
    }

    /// Replaces the list of pictures that are needed, most important first.
    pub fn ask(&self, mut wanted: Vec<RenderKey>, page: usize) {
        let mut work = lock(&self.shared.0);
        wanted.retain(|key| !work.taken.contains(key));
        work.page = page;
        if !wanted.is_empty() {
            self.shared.1.notify_all();
        }
        work.wanted = wanted;
    }

    /// The next finished picture.
    pub fn take(&self) -> Option<(RenderKey, Result<egui::ColorImage, String>)> {
        let done = self.done.try_recv().ok()?;
        lock(&self.shared.0).taken.remove(&done.0);
        Some(done)
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        lock(&self.shared.0).closed = true;
        self.shared.1.notify_all();
    }
}

const MAX_HEIGHT_PX: f32 = 3000.0;
/// Graphics cards refuse larger pictures, which would end the program.
const MAX_WIDTH_PX: f32 = 4096.0;

pub fn render_page(bytes: Arc<Vec<u8>>, page_index: usize, target_width: u32) -> Result<RenderedPage, String> {
    guarded(|| draw_page(bytes, page_index, target_width))
}

fn draw_page(bytes: Arc<Vec<u8>>, page_index: usize, target_width: u32) -> Result<RenderedPage, String> {
    let pdf = Pdf::new(bytes).map_err(|_| t!("The PDF is damaged."))?;
    let pages = pdf.pages();
    let page = pages.get(page_index).ok_or_else(|| t!("Page out of range.").to_string())?;
    let pixmap = draw(page, &RenderCache::new(), target_width);
    let size = [pixmap.width() as usize, pixmap.height() as usize];
    if size[0] == 0 || size[1] == 0 {
        return Err(t!("Rendered page is empty.").into());
    }
    Ok(RenderedPage { size, rgba: pixmap.data_as_u8_slice().to_vec() })
}

fn picture(pixmap: &Pixmap) -> Result<egui::ColorImage, String> {
    let size = [pixmap.width() as usize, pixmap.height() as usize];
    if size[0] == 0 || size[1] == 0 {
        return Err(t!("Rendered page is empty.").into());
    }
    // Nothing is transparent, because pages are drawn on white.
    Ok(egui::ColorImage::from_rgba_premultiplied(size, pixmap.data_as_u8_slice()))
}

fn draw<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, target_width: u32) -> Pixmap {
    let (w, h) = page.render_dimensions();
    let w = w.max(1.0);
    let h = h.max(1.0);
    // Pages can claim to be huge, so there is no lower limit.
    let scale = (target_width as f32 / w).min(6.0).min(MAX_HEIGHT_PX / h).min(MAX_WIDTH_PX / w);
    let settings = RenderSettings::default();
    let interp = InterpreterSettings::default();
    let pixmap_settings = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
    render(page, cache, &interp, &settings, &pixmap_settings)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A PDF with one line of text per page. `tag` marks the embedded part of the font.
    pub fn sample(texts: &[&str], tag: &str) -> Vec<u8> {
        let mut pdf = format!(
            "%PDF-1.5\n1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n\
            3 0 obj\n<</Type/Font/Subtype/Type1/BaseFont/{tag}+Helvetica/FirstChar {}>>\nendobj\n",
            tag.len()
        );
        let kids: String = (0..texts.len()).map(|i| format!("{} 0 R ", 10 + 2 * i)).collect();
        pdf += &format!("2 0 obj\n<</Type/Pages/Count {}/Kids[{kids}]>>\nendobj\n", texts.len());
        for (i, text) in texts.iter().enumerate() {
            let (page, stream) = (10 + 2 * i, format!("BT /F1 24 Tf 20 50 Td ({text}) Tj ET"));
            pdf += &format!(
                "{page} 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Resources<</Font<</F1 3 0 R>>>>/Contents {} 0 R\
                /Annots[<</Type/Annot/Subtype/Link/Rect[0 0 9 9]/Dest({tag})>>]>>\nendobj\n\
                {} 0 obj\n<</Length {}>>\nstream\n{stream}\nendstream\nendobj\n",
                page + 1,
                page + 1,
                stream.len()
            );
        }
        (pdf + "trailer\n<</Root 1 0 R>>\n%%EOF\n").into_bytes()
    }

    #[test]
    fn only_changed_pages_look_different() {
        let looks = |texts: &[&str], tag: &str| Document::open(sample(texts, tag)).unwrap().looks;
        let before = looks(&["one", "two", "three"], "ABCDEF");
        assert!(before[0] != before[1]);
        let after = looks(&["one", "2", "three", "four"], "GHIJKL");
        assert_eq!((after[0], after[2]), (before[0], before[2]), "other links and another part of the same font");
        assert_ne!(after[1], before[1]);
        assert!(Document::open(b"not a PDF".to_vec()).is_err());
    }

    #[test]
    fn huge_pages_make_small_pictures() {
        for size in ["900000 900000", "900000 1", "1 900000", "0 0", "-5 1e30"] {
            let text = format!(
                "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
                 3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 {size}]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF"
            );
            if let Ok(page) = render_page(Arc::new(text.into_bytes()), 0, 1400) {
                assert!(page.size[0] <= 1500 && page.size[1] <= 3001, "{size}: {:?}", page.size);
            }
        }
    }
}
