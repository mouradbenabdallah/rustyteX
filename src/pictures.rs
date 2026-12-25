// Writing the PDF is slow because xdvipdfmx unpacks and compresses every PNG picture again each
// time. So each picture is made ready once, as a small PDF that xdvipdfmx only has to copy, and the
// file with the pages is pointed to it.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::images;
use crate::kept::{self, Row};
use crate::store::guarded;
use image::codecs::png::{CompressionType, FilterType, PngDecoder, PngEncoder};
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder};

type Version = (u64, SystemTime);

/// What is wrong with a picture that LaTeX reads without a word.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Flaw {
    /// It cannot be shown. A gray box is in its place.
    Damaged,
    /// A photo without its end.
    Cut,
    /// A photo that other programs turn, because the camera was held like that.
    Turned,
}

#[derive(Debug)]
struct Known {
    version: Version,
    /// Its ready form, if it has one.
    ready: Option<PathBuf>,
    flaw: Option<Flaw>,
}

/// Pictures that are ready, in a folder of their own.
#[derive(Default)]
pub struct Pictures {
    folder: PathBuf,
    known: HashMap<PathBuf, Known>,
    count: usize,
    /// Leave the folder for the next start of the program.
    pub keep: bool,
}

impl Pictures {
    /// Pictures that are ready.
    #[cfg(test)]
    pub fn ready(&self) -> usize {
        self.known.values().filter(|known| known.ready.is_some()).count()
    }

    pub fn new(folder: PathBuf) -> Self {
        Self { folder, known: HashMap::new(), count: 0, keep: false }
    }

    pub fn rows(&self) -> Vec<Row> {
        let row = |(path, known): (&PathBuf, &Known)| {
            // What is wrong with a picture is found again.
            let ready = known.ready.as_ref().filter(|_| known.flaw.is_none())?;
            let [len, time] = kept::stamp(Some((known.version.0, Some(known.version.1))));
            Some(vec!["picture".to_owned(), kept::name(path), len, time, kept::name(ready)])
        };
        let mut rows: Vec<Row> = self.known.iter().filter_map(row).collect();
        rows.push(vec!["pictures".to_owned(), self.count.to_string()]);
        rows
    }

    /// Reads what `rows` wrote.
    pub fn restore(&mut self, row: &[&str]) {
        match row {
            ["pictures", count] => self.count = count.parse().unwrap_or(0),
            ["picture", path, len, time, ready] => {
                let ready = Some(PathBuf::from(ready)).filter(|r| r.is_file());
                if let (Some((len, Some(time))), true) = (kept::read_stamp(len, time), ready.is_some()) {
                    self.known.insert(path.into(), Known { version: (len, time), ready, flaw: None });
                }
            }
            _ => {}
        }
    }

    /// Points the pages to pictures that are ready. None if there is nothing to change.
    pub fn replace(&mut self, pages: &[u8], project: &Path) -> Option<Vec<u8>> {
        let found = used(pages, project);
        let kinds = ["png", "jpg", "jpeg"];
        let prepared = |path: &&PathBuf| path.extension().is_some_and(|e| kinds.iter().any(|kind| e.eq_ignore_ascii_case(kind)));
        self.prepare(found.iter().map(|(_, _, path)| path).filter(prepared));
        let mut changes = Vec::new();
        for (special, name, path) in found {
            let ready = self.known.get(&path).and_then(|known| known.ready.as_ref()?.to_str());
            // These characters would need to be written differently.
            if let Some(ready) = ready.map(|r| r.replace('\\', "/")).filter(|r| !r.contains(['(', ')'])) {
                changes.push((special, name, ready.into_bytes()));
            }
        }
        if changes.is_empty() {
            None
        } else {
            rewrite(pages, &changes)
        }
    }

    /// Puts a gray box in the place of damaged pictures, which would stop the whole PDF. Returns
    /// whether there are any that it did not know.
    pub fn leave_out(&mut self, pages: &[u8], project: &Path) -> bool {
        let mut any = false;
        for (.., path) in used(pages, project) {
            if self.known.get(&path).is_some_and(|known| known.ready.is_some()) {
                continue;
            }
            let (Some(version), Ok(file)) = (version(&path), fs::read(&path)) else {
                continue;
            };
            let works = || match image::load_from_memory(&file) {
                Err(e) if !matches!(e, image::ImageError::Limits(_)) => Err(String::new()),
                _ => Ok(()),
            };
            if !file.starts_with(b"\x89PNG") || guarded(works).is_ok() {
                continue;
            }
            self.count += 1;
            let target = self.folder.join(format!("{}.pdf", self.count));
            let made = fs::create_dir_all(&self.folder).and_then(|()| fs::write(&target, gray_box(&file)));
            if made.is_ok() {
                self.known.insert(path, Known { version, ready: Some(target), flaw: Some(Flaw::Damaged) });
                any = true;
            }
        }
        any
    }

    /// What is wrong with the pictures of these pages, as lines for the log.
    pub fn flaws(&self, pages: &[u8], project: &Path) -> String {
        let mut lines: Vec<String> = Vec::new();
        for (_, name, path) in used(pages, project) {
            let name = String::from_utf8_lossy(&pages[name]);
            let line = match self.known.get(&path).and_then(|known| known.flaw) {
                Some(Flaw::Damaged) => format!("\n! Unable to load picture or PDF file '{name}'.\n"),
                Some(Flaw::Cut) => format!("\n{CUT}'{name}'\n"),
                Some(Flaw::Turned) => format!("\n{TURNED}'{name}'\n"),
                None => continue,
            };
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        lines.concat()
    }

    fn prepare<'a>(&mut self, pictures: impl Iterator<Item = &'a PathBuf>) {
        let mut work: Vec<(PathBuf, Version, PathBuf)> = Vec::new();
        for path in pictures {
            // Missing here means that TeX found it somewhere else.
            let Some(version) = version(path) else {
                self.known.remove(path);
                continue;
            };
            // The ready form may have been deleted, for example when somebody cleaned up the disk.
            let there = |known: &Known| known.version == version && known.ready.as_ref().is_none_or(|ready| ready.is_file());
            if self.known.get(path).is_some_and(there) || work.iter().any(|(p, ..)| p == path) {
                continue;
            }
            self.count += 1;
            work.push((path.clone(), version, self.folder.join(format!("{}.pdf", self.count))));
        }
        if work.is_empty() || fs::create_dir_all(&self.folder).is_err() {
            return;
        }
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8).min(work.len());
        let next = AtomicUsize::new(0);
        let done = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    while let Some((path, version, target)) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let known = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
                            let pdf = std::panic::catch_unwind(|| fs::read(path).ok().and_then(|png| to_pdf(&png))).ok().flatten();
                            let ready = pdf.filter(|pdf| fs::write(target, pdf).is_ok()).map(|_| target.clone());
                            Known { version: *version, ready, flaw: None }
                        } else {
                            Known { version: *version, ready: None, flaw: photo_flaw(path).ok().flatten() }
                        };
                        if let Ok(mut done) = done.lock() {
                            done.push((path.clone(), known));
                        }
                    }
                });
            }
        });
        for (path, known) in done.into_inner().unwrap_or_else(|e| e.into_inner()) {
            if let Some(old) = self.known.insert(path, known).and_then(|old| old.ready) {
                let _ = fs::remove_file(old);
            }
        }
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        if !self.keep && !self.folder.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }
}

fn version(path: &Path) -> Option<Version> {
    let file = fs::metadata(path).ok()?;
    Some((file.len(), file.modified().ok()?))
}

/// The log says these before the name of a photo.
pub const CUT: &str = "rustyteX Warning: A photo without its end: ";
pub const TURNED: &str = "rustyteX Warning: A photo that lies on its side: ";

/// Finds what is wrong with a JPEG photo. Reads only its start and its end, if nothing is.
fn photo_flaw(path: &Path) -> std::io::Result<Option<Flaw>> {
    let mut file = fs::File::open(path)?;
    let mut bytes = vec![0; 128 * 1024];
    let mut len = 0;
    while let n @ 1.. = file.read(&mut bytes[len..])? {
        len += n;
    }
    bytes.truncate(len);
    if !bytes.starts_with(b"\xff\xd8") {
        return Ok(None);
    }
    let turned = images::orientation(&bytes) != Orientation::NoTransforms;
    let mut end = [0; 64];
    let from = file.metadata()?.len().saturating_sub(end.len() as u64);
    file.seek(SeekFrom::Start(from))?;
    let len = file.read(&mut end)?;
    // Some programs fill up the end of a file.
    let end = end[..len].trim_ascii_end();
    let end = &end[..end.iter().rposition(|b| *b != 0).map_or(0, |last| last + 1)];
    if !end.ends_with(b"\xff\xd9") && !images::has_end(&fs::read(path)?) {
        return Ok(Some(Flaw::Cut));
    }
    Ok(turned.then_some(Flaw::Turned))
}

fn number(bytes: &[u8], at: usize, len: usize) -> Option<usize> {
    Some(bytes.get(at..at.checked_add(len)?)?.iter().fold(0, |n, b| n << 8 | usize::from(*b)))
}

/// Where the parts of the page file start that have to change together.
#[derive(Clone, PartialEq, Debug)]
enum Part {
    /// A special command: its first byte, and its text.
    Special(usize, Range<usize>),
    Page(usize),
    /// The end, with the place of its last part.
    End(usize, usize),
}

/// Reads the file that XeTeX writes for xdvipdfmx (XDV) from start to end. None if it has anything
/// unknown in it.
fn parts(pages: &[u8]) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    let mut at = 0;
    let mut end = None;
    loop {
        let start = at;
        let code = usize::from(*pages.get(at)?);
        at += 1;
        let glyphs = |at: usize| Some(6 + 10 * number(pages, at + 4, 2)?);
        let skip = match code {
            0..=127 | 138 | 140..=142 | 147 | 152 | 161 | 166 | 171..=234 | 250 | 251 => 0,
            128..=131 => code - 127,
            132 | 137 => 8,
            133..=136 => code - 132,
            139 => {
                parts.push(Part::Page(start));
                44
            }
            143..=146 => code - 142,
            148..=151 => code - 147,
            153..=156 => code - 152,
            157..=160 => code - 156,
            162..=165 => code - 161,
            167..=170 => code - 166,
            235..=238 => code - 234,
            239..=242 => {
                let size = code - 238;
                let len = number(pages, at, size)?;
                parts.push(Part::Special(start, at + size..(at + size).checked_add(len)?));
                size + len
            }
            243..=246 => {
                let name = at + code - 242 + 12;
                code - 242 + 14 + number(pages, name, 1)? + number(pages, name + 1, 1)?
            }
            247 => 14 + number(pages, at + 13, 1)?,
            248 => {
                end = Some(start);
                28
            }
            249 => {
                parts.push(Part::End(end?, start));
                return Some(parts);
            }
            252 => {
                let flags = number(pages, at + 8, 2)?;
                // Color, width, slant and weight.
                let extra = [0x0200, 0x1000, 0x2000, 0x4000].iter().filter(|f| flags & **f != 0).count();
                15 + number(pages, at + 10, 1)? + 4 * extra
            }
            253 => glyphs(at)?,
            254 => {
                let text = 2 + 2 * number(pages, at, 2)?;
                text + glyphs(at + text)?
            }
            _ => return None,
        };
        at = at.checked_add(skip).filter(|at| *at <= pages.len())?;
    }
}

fn specials(pages: &[u8]) -> Option<Vec<Part>> {
    Some(parts(pages)?.into_iter().filter(|p| matches!(p, Part::Special(..))).collect())
}

/// The pictures on these pages: the command, the place of the name in it, and the file.
fn used(pages: &[u8], project: &Path) -> Vec<(Part, Range<usize>, PathBuf)> {
    let picture = |special: Part| {
        let name = picture_name(pages, &special)?;
        let path = project.join(std::str::from_utf8(&pages[name.clone()]).ok()?);
        Some((special, name, path))
    };
    specials(pages).unwrap_or_default().into_iter().filter_map(picture).collect()
}

/// The file name in a command such as `pdf:image width 100pt (images/plot.png)`.
fn picture_name(pages: &[u8], special: &Part) -> Option<Range<usize>> {
    let Part::Special(_, text) = special else {
        return None;
    };
    let command = pages.get(text.clone())?;
    if !command.starts_with(b"pdf:image ") {
        return None;
    }
    let open = command.iter().position(|b| *b == b'(')?;
    let close = command.iter().rposition(|b| *b == b')')?;
    let name = command.get(open + 1..close)?;
    let plain = !name.is_empty() && !name.iter().any(|b| b"()\\".contains(b));
    plain.then_some(text.start + open + 1..text.start + close)
}

/// Puts other names into the page file, and corrects the places it contains.
fn rewrite(pages: &[u8], changes: &[(Part, Range<usize>, Vec<u8>)]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(pages.len() + changes.len() * 128);
    let mut copied = 0;
    let mut changes = changes.iter().peekable();
    let mut last_page = u32::MAX;
    for part in parts(pages)? {
        match &part {
            Part::Special(start, text) => {
                let Some((_, name, new)) = changes.next_if(|(changed, ..)| *changed == part) else {
                    continue;
                };
                out.extend(&pages[copied..*start]);
                let len = text.len() - name.len() + new.len();
                out.push(242);
                out.extend(u32::try_from(len).ok()?.to_be_bytes());
                out.extend(&pages[text.start..name.start]);
                out.extend(new);
                out.extend(&pages[name.end..text.end]);
                copied = text.end;
            }
            Part::Page(start) => {
                // Each page has ten numbers, and the place of the page before it.
                out.extend(&pages[copied..start + 41]);
                let here = u32::try_from(out.len() - 41).ok()?;
                out.extend(last_page.to_be_bytes());
                last_page = here;
                copied = start + 45;
            }
            Part::End(start, last) => {
                out.extend(&pages[copied..*start]);
                let end = u32::try_from(out.len()).ok()?;
                out.push(248);
                out.extend(last_page.to_be_bytes());
                out.extend(&pages[start + 5..*last]);
                out.push(249);
                out.extend(end.to_be_bytes());
                out.push(*pages.get(last + 5)?);
                out.extend([223; 4]);
                while out.len() % 4 != 0 {
                    out.push(223);
                }
            }
        }
    }
    Some(out)
}

/// The parts of a PNG file that matter here.
#[derive(Default)]
struct Png<'a> {
    width: u32,
    height: u32,
    depth: u8,
    kind: u8,
    interlaced: bool,
    /// The size in points of one pixel.
    pixel: Option<(f64, f64)>,
    palette: Option<&'a [u8]>,
    transparent: bool,
    intent: Option<u8>,
    gamma: Option<f64>,
    /// White, red, green and blue as x and y.
    primaries: Option<[f64; 8]>,
    data: Vec<u8>,
}

fn read_png(file: &[u8]) -> Option<Png<'_>> {
    let mut png = Png::default();
    read_parts(file, &mut png)?;
    (png.width > 0 && png.height > 0).then_some(png)
}

/// None if something is missing in the file.
fn read_parts<'a>(file: &'a [u8], png: &mut Png<'a>) -> Option<()> {
    let mut at = file.starts_with(b"\x89PNG\r\n\x1a\n").then_some(8)?;
    loop {
        let len = number(file, at, 4)?;
        let kind = file.get(at + 4..at + 8)?;
        let data = file.get(at + 8..(at + 8).checked_add(len)?)?;
        let value = |i: usize| number(data, i * 4, 4).map(|n| n as f64);
        match kind {
            b"IHDR" if len == 13 => {
                (png.width, png.height) = (number(data, 0, 4)? as u32, number(data, 4, 4)? as u32);
                (png.depth, png.kind, png.interlaced) = (data[8], data[9], data[12] != 0);
            }
            b"pHYs" if len == 9 && data[8] == 1 => {
                let size = |n: f64| if n > 0.0 { 72.0 / 0.0254 / n } else { 1.0 };
                png.pixel = Some((size(value(0)?), size(value(1)?)));
            }
            b"PLTE" => png.palette = Some(data),
            b"tRNS" => png.transparent = true,
            b"sRGB" => png.intent = data.first().copied(),
            b"gAMA" => png.gamma = value(0).map(|n| n / 100_000.0),
            b"cHRM" if len == 32 => {
                let mut all = [0.0; 8];
                for (i, one) in all.iter_mut().enumerate() {
                    *one = value(i)? / 100_000.0;
                }
                png.primaries = Some(all);
            }
            b"IDAT" => png.data.extend(data),
            b"IEND" => return Some(()),
            _ => {}
        }
        at += 12 + len;
    }
}

/// The colors as numbers that do not depend on the screen, described like xdvipdfmx does.
fn calibrated(gray: bool, gamma: f64, [xw, yw, xr, yr, xg, yg, xb, yb]: [f64; 8]) -> Option<String> {
    let (zr, zg, zb) = (1.0 - xr - yr, 1.0 - xg - yg, 1.0 - xb - yb);
    let det = xr * (yg * zb - zg * yb) - xg * (yr * zb - zr * yb) + xb * (yr * zg - zr * yg);
    if xw <= 0.0 || yw < 1e-10 || det.abs() < 1e-10 || gamma < 0.01 {
        return None;
    }
    let (x, z) = (xw / yw, (1.0 - xw - yw) / yw);
    if gray {
        return Some(format!("[/CalGray<</WhitePoint[{x:.5} 1 {z:.5}]/Gamma {gamma:.5}>>]"));
    }
    let r = (x * (yg * zb - zg * yb) - xg * (zb - z * yb) + xb * (zg - z * yg)) / det;
    let g = (xr * (zb - z * yb) - x * (yr * zb - zr * yb) + xb * (yr * z - zr)) / det;
    let b = (xr * (yg * z - zg) - xg * (yr * z - zr) + x * (yr * zg - zr * yg)) / det;
    let matrix = [r * xr, r * yr, r * zr, g * xg, g * yg, g * zg, b * xb, b * yb, b * zb].map(|n| format!("{n:.5}")).join(" ");
    Some(format!("[/CalRGB<</WhitePoint[{x:.5} 1 {z:.5}]/Gamma[{gamma:.5} {gamma:.5} {gamma:.5}]/Matrix[{matrix}]>>]"))
}

/// Compresses pixels. Returns the data that a PNG file would have.
fn compress(pixels: &[u8], png: &Png, color: ExtendedColorType) -> Option<Vec<u8>> {
    let mut file = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut file, CompressionType::Level(6), FilterType::Adaptive);
    encoder.write_image(pixels, png.width, png.height, color).ok()?;
    Some(read_png(&file)?.data)
}

/// A PDF in the size of this PNG picture, with a crossed box.
fn gray_box(file: &[u8]) -> Vec<u8> {
    let mut png = Png::default();
    // What is there of it. The size comes first.
    let _ = read_parts(file, &mut png);
    let pixel = png.pixel.unwrap_or((1.0, 1.0));
    let (width, height) = (f64::from(png.width.max(1)) * pixel.0, f64::from(png.height.max(1)) * pixel.1);
    let line = width.min(height) / 100.0;
    let (left, right, bottom, top) = (line / 2.0, width - line / 2.0, line / 2.0, height - line / 2.0);
    let drawing = format!(
        "0.93 g 0 0 {width:.3} {height:.3} re f 0.6 G {line:.4} w {left:.3} {bottom:.3} m {right:.3} {top:.3} l \
         {left:.3} {top:.3} m {right:.3} {bottom:.3} l {left:.3} {bottom:.3} {:.3} {:.3} re S",
        right - left,
        top - bottom
    );
    let mut pdf = Pdf::default();
    pdf.add("<</Type/Catalog/Pages 2 0 R>>");
    pdf.add("<</Type/Pages/Kids[3 0 R]/Count 1>>");
    pdf.add(&format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {width:.5} {height:.5}]/Resources<<>>/Contents 4 0 R>>"));
    pdf.stream("", drawing.as_bytes());
    pdf.finish()
}

/// Splits pixels into their colors and their opacity.
fn split(pixels: &[u8], colors: usize, bytes: usize) -> (Vec<u8>, Vec<u8>) {
    let (color, pixel) = (colors * bytes, (colors + 1) * bytes);
    let (mut a, mut b) = (Vec::with_capacity(pixels.len()), Vec::with_capacity(pixels.len() / (colors + 1)));
    for one in pixels.chunks_exact(pixel) {
        a.extend(&one[..color]);
        b.extend(&one[color..]);
    }
    (a, b)
}

/// Samples of 16 bits as bytes.
fn bytes(samples: &[u16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_ne_bytes()).collect()
}

/// Makes a PDF with the picture as its only page, in the picture's natural size.
fn to_pdf(file: &[u8]) -> Option<Vec<u8>> {
    let png = read_png(file)?;
    // xdvipdfmx sizes these pictures in a way of its own.
    if png.pixel.is_some_and(|(x, y)| (x / y - 1.0).abs() > 0.001) {
        return None;
    }
    let mut decoder = PngDecoder::new(std::io::Cursor::new(file)).ok()?;
    decoder.set_limits(image::Limits::default()).ok()?;
    let profile = decoder.icc_profile().ok().flatten();
    // Also shows that the data is not damaged.
    let picture = DynamicImage::from_decoder(decoder).ok()?;

    let gray = matches!(png.kind, 0 | 4);
    let (channels, name) = if gray { (1, "DeviceGray") } else { (3, "DeviceRGB") };
    let profile = profile.filter(|p| p.get(16..20) == Some(if gray { b"GRAY" } else { b"RGB " }));
    const SRGB: [f64; 8] = [0.3127, 0.329, 0.64, 0.33, 0.3, 0.6, 0.15, 0.06];
    let mut space = if profile.is_some() {
        "[/ICCBased 7 0 R]".to_owned()
    } else if png.intent.is_some() {
        calibrated(gray, 2.2, SRGB)?
    } else {
        let gamma = png.gamma.map_or(2.2, |g| 1.0 / g);
        png.primaries.and_then(|p| calibrated(gray, gamma, p)).unwrap_or_else(|| format!("/{name}"))
    };
    let intent = png.intent.and_then(|i| ["Perceptual", "RelativeColorimetric", "Saturation", "AbsoluteColorimetric"].get(usize::from(i)));
    let intent = intent.map_or(String::new(), |i| format!("/Intent/{i}"));

    let see_through = matches!(png.kind, 4 | 6) || png.transparent;
    let copied = !png.interlaced && !matches!(png.kind, 4 | 6);
    let depth = if copied { png.depth } else { png.depth.max(8) };
    let (mut color, mut opacity) = (Vec::new(), Vec::new());
    if see_through || !copied {
        let wide = depth == 16;
        let sample = if wide { 2 } else { 1 };
        let pixels = match (gray, see_through, wide) {
            (true, true, false) => picture.into_luma_alpha8().into_raw(),
            (true, false, false) => picture.into_luma8().into_raw(),
            (false, true, false) => picture.into_rgba8().into_raw(),
            (false, false, false) => picture.into_rgb8().into_raw(),
            (true, true, true) => bytes(&picture.into_luma_alpha16().into_raw()),
            (true, false, true) => bytes(&picture.into_luma16().into_raw()),
            (false, true, true) => bytes(&picture.into_rgba16().into_raw()),
            (false, false, true) => bytes(&picture.into_rgb16().into_raw()),
        };
        (color, opacity) = if see_through { split(&pixels, channels, sample) } else { (pixels, Vec::new()) };
        // Many screenshots could be transparent but are not.
        if opacity.iter().all(|a| *a == 255) {
            opacity.clear();
        }
    }
    let plain = |gray: bool, depth: u8| match (gray, depth) {
        (true, 16) => ExtendedColorType::L16,
        (true, _) => ExtendedColorType::L8,
        (false, 16) => ExtendedColorType::Rgb16,
        (false, _) => ExtendedColorType::Rgb8,
    };
    let data = if copied { png.data.clone() } else { compress(&color, &png, plain(gray, depth))? };
    let mut data_channels = channels;
    if copied && png.kind == 3 {
        let palette = png.palette.filter(|p| !p.is_empty() && p.len() % 3 == 0)?;
        let hex: String = palette.iter().map(|b| format!("{b:02x}")).collect();
        space = format!("[/Indexed {space} {} <{hex}>]", palette.len() / 3 - 1);
        data_channels = 1;
    }

    let (width, height) = (png.width, png.height);
    let pixel = png.pixel.unwrap_or((1.0, 1.0));
    let (right, top) = (f64::from(width) * pixel.0, f64::from(height) * pixel.1);
    let image = |space: &str, channels: usize, depth: u8, more: &str| {
        format!(
            "/Type/XObject/Subtype/Image/Width {width}/Height {height}/ColorSpace {space}/BitsPerComponent {depth}{more}\
             /Filter/FlateDecode/DecodeParms<</Predictor 15/Colors {channels}/BitsPerComponent {depth}/Columns {width}>>"
        )
    };
    let mask = if opacity.is_empty() { "" } else { "/SMask 6 0 R" };
    let mut pdf = Pdf::default();
    pdf.add("<</Type/Catalog/Pages 2 0 R>>");
    pdf.add("<</Type/Pages/Kids[3 0 R]/Count 1>>");
    pdf.add(&format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {right:.5} {top:.5}]/Resources<</XObject<</I 4 0 R>>>>/Contents 5 0 R>>"));
    pdf.stream(&image(&space, data_channels, depth, &format!("{intent}{mask}")), &data);
    pdf.stream("", format!("{right:.5} 0 0 {top:.5} 0 0 cm /I Do").as_bytes());
    if opacity.is_empty() {
        pdf.add("null");
    } else {
        // Colors from a palette have fewer bits than their opacity.
        let depth = if depth == 16 { 16 } else { 8 };
        pdf.stream(&image("/DeviceGray", 1, depth, ""), &compress(&opacity, &png, plain(true, depth))?);
    }
    if let Some(profile) = profile {
        pdf.stream(&format!("/N {channels}/Alternate/{name}"), &profile);
    }
    Some(pdf.finish())
}

#[derive(Default)]
struct Pdf {
    bytes: Vec<u8>,
    objects: Vec<usize>,
}

impl Pdf {
    fn begin(&mut self) {
        if self.bytes.is_empty() {
            self.bytes.extend(b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n");
        }
        self.objects.push(self.bytes.len());
        self.bytes.extend(format!("{} 0 obj\n", self.objects.len()).bytes());
    }

    fn add(&mut self, object: &str) {
        self.begin();
        self.bytes.extend(object.bytes());
        self.bytes.extend(b"\nendobj\n");
    }

    fn stream(&mut self, entries: &str, data: &[u8]) {
        self.begin();
        self.bytes.extend(format!("<<{entries}/Length {}>>\nstream\n", data.len()).bytes());
        self.bytes.extend(data);
        self.bytes.extend(b"\nendstream\nendobj\n");
    }

    fn finish(mut self) -> Vec<u8> {
        let start = self.bytes.len();
        let size = self.objects.len() + 1;
        self.bytes.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
        for at in &self.objects {
            self.bytes.extend(format!("{at:010} 00000 n \n").bytes());
        }
        self.bytes.extend(format!("trailer\n<</Size {size}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n").bytes());
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::{compile_in, find_texbin, BuildFolder};

    fn png(color: ExtendedColorType, samples: usize, pixel: impl Fn(usize, usize, usize) -> u8) -> Vec<u8> {
        let (w, h) = (60, 40);
        let data: Vec<u8> =
            (0..h).flat_map(|y| (0..w).flat_map(move |x| (0..samples).map(move |c| (x, y, c)))).map(|(x, y, c)| pixel(x, y, c)).collect();
        let mut out = Vec::new();
        PngEncoder::new(&mut out).write_image(&data, w as u32, h as u32, color).unwrap();
        out
    }

    /// Puts another part into a PNG file, before its data.
    fn with(mut file: Vec<u8>, kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut part = (data.len() as u32).to_be_bytes().to_vec();
        part.extend(kind);
        part.extend(data);
        let mut crc = u32::MAX;
        for b in &part[4..] {
            crc ^= u32::from(*b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { 0xedb8_8320 ^ (crc >> 1) } else { crc >> 1 };
            }
        }
        part.extend((!crc).to_be_bytes());
        file.splice(33..33, part);
        file
    }

    /// The pages must look the same as if xdvipdfmx had read the pictures itself.
    #[test]
    fn prepared_pictures_look_the_same() {
        let Some(texbin) = find_texbin() else {
            eprintln!("skipping: no xelatex found");
            return;
        };
        let dir = std::env::temp_dir().join(format!("rustytex-pictures-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("my images")).unwrap();
        let wave = |x: usize, y: usize, c: usize| ((x * 4 + y * 3) * (c + 1) % 256) as u8;
        let rgba = png(ExtendedColorType::Rgba8, 4, wave);
        let numbers = |all: &[u32]| all.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
        let palette =
            with(png(ExtendedColorType::L8, 1, |x, y, _| ((x / 9 + y / 9) % 3) as u8), b"PLTE", &[200, 0, 0, 0, 160, 0, 0, 0, 220]);
        let palette = {
            let mut p = palette;
            p[25] = 3;
            fix_header(&mut p);
            p
        };
        let mut clear = palette.clone();
        // After the palette, which has 12 + 9 bytes.
        let tail = with(vec![0; 33], b"tRNS", &[255, 100, 0]).split_off(33);
        clear.splice(54..54, tail);
        let files = [
            ("rgb", png(ExtendedColorType::Rgb8, 3, wave)),
            ("gray", png(ExtendedColorType::L8, 1, wave)),
            ("grayalpha", png(ExtendedColorType::La8, 2, wave)),
            ("rgba", rgba.clone()),
            ("opaque", png(ExtendedColorType::Rgba8, 4, |x, y, c| if c == 3 { 255 } else { wave(x, y, c) })),
            ("wide", png(ExtendedColorType::Rgb16, 6, wave)),
            ("widealpha", png(ExtendedColorType::Rgba16, 8, wave)),
            ("srgb", with(rgba.clone(), b"sRGB", &[0])),
            ("dense", with(rgba.clone(), b"pHYs", &[0, 0, 0x2e, 0x23, 0, 0, 0x2e, 0x23, 1])),
            ("primaries", with(rgba, b"cHRM", &numbers(&[31270, 32900, 64000, 33000, 21000, 71000, 15000, 6000]))),
            ("palette", palette),
            ("clear", clear),
        ];
        let mut body = String::new();
        for (name, data) in &files {
            assert!(to_pdf(data).is_some(), "{name} is not prepared");
            fs::write(dir.join("my images").join(format!("{name}.png")), data).unwrap();
            body += &format!("\\colorbox{{yellow}}{{\\includegraphics{{my images/{name}.png}}}}\n\n\\includegraphics[angle=20,width=3cm,trim=10 5 5 5,clip]{{./my images/{name}.png}}\\newpage\n");
        }
        let main = dir.join("main.tex");
        fs::write(&main, format!("\\documentclass{{article}}\\usepackage{{graphicx,xcolor}}\\begin{{document}}\n{body}\\end{{document}}"))
            .unwrap();
        let mut folder = BuildFolder::new();
        let fast = compile_in(&mut folder, &dir, &main, &texbin, &Default::default());
        assert!(fast.ok, "{}", fast.log);
        assert!(folder.pictures.ready() >= files.len(), "{:?}", folder.pictures.known);
        assert!(!fast.log.contains("again without"), "{}", fast.log);
        folder.plain_pictures = true;
        let plain = compile_in(&mut folder, &dir, &main, &texbin, &Default::default());
        assert!(plain.ok, "{}", plain.log);
        let (fast, plain) = (std::sync::Arc::new(fast.pdf.unwrap()), std::sync::Arc::new(plain.pdf.unwrap()));
        for (i, (name, _)) in files.iter().enumerate() {
            let a = crate::pdf::render_page(fast.clone(), i, 900).unwrap();
            let b = crate::pdf::render_page(plain.clone(), i, 900).unwrap();
            assert_eq!(a.size, b.size);
            assert!(a.rgba.iter().any(|c| *c != 255), "{name}: the page is empty");
            let different = a.rgba.iter().zip(&b.rgba).filter(|(a, b)| a.abs_diff(**b) > 3).count();
            // Edges may be rounded differently by a pixel.
            assert!(different * 1000 < a.rgba.len(), "{name}: {different} of {} values differ", a.rgba.len());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    fn fix_header(file: &mut Vec<u8>) {
        let header = file[16..29].to_vec();
        let rest = file.split_off(33);
        file.truncate(8);
        file.extend([0; 25]);
        let part = with(file.clone(), b"IHDR", &header).split_off(33);
        file.truncate(8);
        file.extend(part);
        file.extend(rest);
    }

    #[test]
    fn broken_files_change_nothing() {
        let good = png(ExtendedColorType::Rgba8, 4, |x, _, _| x as u8);
        assert!(to_pdf(&good).is_some());
        for cut in [0, 7, 20, 40, good.len() / 2, good.len() - 20] {
            assert!(to_pdf(&good[..cut]).is_none());
        }
        assert!(to_pdf(&with(good.clone(), b"pHYs", &[0, 0, 0x2e, 0x23, 0, 0, 0x17, 0x11, 1])).is_none());
        let mut huge = good;
        huge[16..24].fill(0x7f);
        fix_header(&mut huge);
        assert!(to_pdf(&huge).is_none());
        let mut pictures = Pictures::new(std::env::temp_dir().join("rustytex-never-made"));
        for pages in [&b""[..], &[139; 30], &[242, 255, 255, 255, 255], &[248; 60], &[255], &[254, 255, 255]] {
            assert!(pictures.replace(pages, Path::new("")).is_none());
        }
    }
}
