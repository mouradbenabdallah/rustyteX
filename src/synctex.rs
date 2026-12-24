// Reads SyncTeX data, which links places in the PDF to lines in the source files.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

/// SyncTeX positions are in scaled points; the preview uses PDF points.
const UNITS_PER_POINT: f32 = 65781.76;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Area {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    fn size(&self) -> f32 {
        (self.right - self.left) * (self.bottom - self.top)
    }

    fn union(self, o: Self) -> Self {
        Self {
            left: self.left.min(o.left),
            top: self.top.min(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.max(o.bottom),
        }
    }
}

/// A printed line of text.
#[derive(Clone)]
struct Row {
    page: usize,
    area: Area,
    /// Source file, source line and horizontal position of the pieces in the row.
    pieces: Vec<(u32, usize, f32)>,
}

#[derive(Clone, Default)]
pub struct SyncTex {
    /// Project-relative names of the source files, by SyncTeX number.
    files: HashMap<u32, String>,
    rows: Vec<Row>,
}

/// Makes a path from TeX relative to the project folder. None for files outside of it.
fn relative(path: &str, root: &str) -> Option<String> {
    let path = path.replace('\\', "/").replace("/./", "/");
    if let Some(rest) = path.strip_prefix("./") {
        return Some(rest.to_owned());
    }
    let (same, rest) = (path.get(..root.len())?, path.get(root.len()..)?);
    let matches = if cfg!(windows) { same.eq_ignore_ascii_case(root) } else { same == root };
    matches.then(|| rest.strip_prefix('/').map(str::to_owned)).flatten()
}

/// Splits `file,line:x,y:w,h,d` into numbers. The size is missing for some records.
fn numbers(record: &str) -> Vec<f32> {
    record.split([',', ':']).map_while(|n| n.parse::<f32>().ok()).collect()
}

impl SyncTex {
    pub fn parse(text: &str, root: &Path) -> Self {
        let root = root.to_string_lossy().replace('\\', "/");
        let root = root.trim_end_matches('/');
        let mut out = Self::default();
        // Without a PDF, XeTeX counts from one inch inside the page.
        let (mut left, mut top) = (0.0, 0.0);
        let mut page = 0usize;
        // The boxes around the current record; None for vertical boxes.
        let mut open: Vec<Option<Row>> = Vec::new();
        for line in text.lines() {
            if let Some(input) = line.strip_prefix("Input:") {
                if let Some((number, path)) = input.split_once(':') {
                    if let (Ok(number), Some(file)) = (number.parse(), relative(path, root)) {
                        out.files.insert(number, file);
                    }
                }
                continue;
            }
            if let Some((axis, offset)) = line.split_once(" Offset:").filter(|_| page == 0) {
                let offset = offset.trim().parse().unwrap_or(0.0);
                match axis {
                    "X" => left = offset,
                    "Y" => top = offset,
                    _ => {}
                }
                continue;
            }
            let Some(first) = line.chars().next().filter(char::is_ascii) else {
                continue;
            };
            let rest = &line[1..];
            match first {
                '{' => page = rest.parse().unwrap_or(0),
                '[' => open.push(None),
                '(' => {
                    let n = numbers(rest);
                    open.push((n.len() >= 7 && page > 0).then(|| {
                        let (x, y) = (n[2] + left, n[3] + top);
                        let at = |v: f32| v / UNITS_PER_POINT;
                        let area = Area { left: at(x), top: at(y - n[5]), right: at(x + n[4]), bottom: at(y + n[6]) };
                        Row { page: page - 1, area, pieces: Vec::new() }
                    }));
                }
                ']' => {
                    open.pop();
                }
                ')' => {
                    if let Some(Some(row)) = open.pop() {
                        if !row.pieces.is_empty() && row.area.size() > 0.0 {
                            out.rows.push(row);
                        }
                    }
                }
                'x' | 'k' | 'g' | '$' | 'h' | 'v' | 'r' => {
                    let n = numbers(rest);
                    if let (Some(Some(row)), true) = (open.last_mut(), n.len() >= 4) {
                        row.pieces.push((n[0] as u32, n[1] as usize, (n[2] + left) / UNITS_PER_POINT));
                    }
                }
                _ => {}
            }
        }
        // Text from packages cannot be opened, so leave it out.
        let files = &out.files;
        for row in &mut out.rows {
            row.pieces.retain(|(file, _, _)| files.contains_key(file));
        }
        out.rows.retain(|row| !row.pieces.is_empty());
        out
    }

    /// On how many different lines of these files the text of a page is.
    pub fn lines_on(&self, page: usize, is_one: impl Fn(&str) -> bool) -> usize {
        let pieces = self.rows.iter().filter(|r| r.page == page).flat_map(|r| &r.pieces);
        let lines = pieces.filter(|(n, ..)| self.files.get(n).is_some_and(|f| is_one(f))).map(|(n, line, _)| (n, line));
        lines.collect::<std::collections::HashSet<_>>().len()
    }

    /// This, but with other pages in place of `old`: `count` pages of `new`, after its first `skipped`.
    pub fn with_pages(&self, old: &Range<usize>, new: SyncTex, skipped: usize, count: usize) -> Self {
        let mut out = Self { files: self.files.clone(), rows: Vec::new() };
        for row in self.rows.iter().filter(|r| !old.contains(&r.page)) {
            let page = if row.page < old.start { row.page } else { row.page - old.len() + count };
            out.rows.push(Row { page, ..row.clone() });
        }
        // The same file can have another number in the draft.
        let after = self.files.keys().max().map_or(0, |n| n + 1);
        out.files.extend(new.files.into_iter().map(|(n, file)| (n + after, file)));
        for mut row in new.rows.into_iter().filter(|r| (skipped..skipped + count).contains(&r.page)) {
            row.page = row.page - skipped + old.start;
            row.pieces.iter_mut().for_each(|p| p.0 += after);
            out.rows.push(row);
        }
        out
    }

    /// The source file and line for a point on a page.
    pub fn source_at(&self, page: usize, x: f32, y: f32) -> Option<(&str, usize)> {
        let on_page = || self.rows.iter().filter(|r| r.page == page);
        let inside = on_page()
            .filter(|r| r.area.contains(x, y))
            .min_by(|a, b| a.area.size().total_cmp(&b.area.size()));
        // Between two lines of text, use the closest one.
        let row = inside.or_else(|| {
            let distance = |r: &Row| (r.area.top - y).max(y - r.area.bottom).max(0.0);
            on_page().filter(|r| distance(r) < 40.0).min_by(|a, b| distance(a).total_cmp(&distance(b)))
        })?;
        let (file, line, _) = row.pieces.iter().min_by(|a, b| (a.2 - x).abs().total_cmp(&(b.2 - x).abs()))?;
        Some((self.files.get(file)?, *line))
    }

    /// The page and area where a source line is printed, or the closest line that is.
    pub fn place_of(&self, file: &str, line: usize) -> Option<(usize, Area)> {
        let number = |n: &u32| self.files.get(n).is_some_and(|f| f == file);
        let pieces = || self.rows.iter().flat_map(|r| r.pieces.iter().map(move |piece| (r, piece)));
        let nearest = pieces()
            .filter(|(_, (n, _, _))| number(n))
            .map(|(_, (_, l, _))| *l)
            .min_by_key(|l| (l.abs_diff(line), *l < line))?;
        let mut found: Option<(usize, Area)> = None;
        for (row, _) in pieces().filter(|(_, (n, l, _))| number(n) && *l == nearest) {
            found = match found {
                None => Some((row.page, row.area)),
                Some((page, area)) if page == row.page => Some((page, area.union(row.area))),
                other => other,
            };
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "SyncTeX Version:1\nInput:1:/home/me/doc/./main.tex\nInput:2:/usr/share/article.cls\n\
        Input:3:/home/me/doc/./parts/two.tex\nContent:\n{1\n[1,7:0,0:0,0,0\n\
        (1,3:6578176,13156352:13156352,657817,0\ng1,3:6578176,13156352\ng2,9:9000000,13156352\n)\n\
        (1,7:6578176,19734528:13156352,657817,0\ng3,2:6578176,19734528\ng3,4:16000000,19734528\n)\n]\n}1\n";

    #[test]
    fn links_pdf_and_source_both_ways() {
        let sync = SyncTex::parse(SAMPLE, Path::new("/home/me/doc"));
        assert_eq!(sync.source_at(0, 110.0, 195.0), Some(("main.tex", 3)));
        assert_eq!(sync.source_at(0, 110.0, 295.0), Some(("parts/two.tex", 2)));
        assert_eq!(sync.source_at(0, 290.0, 295.0), Some(("parts/two.tex", 4)));
        assert_eq!(sync.source_at(0, 110.0, 700.0), None);
        assert_eq!(sync.source_at(1, 110.0, 195.0), None);
        let (page, area) = sync.place_of("parts/two.tex", 3).unwrap();
        assert_eq!(page, 0);
        assert!((area.top - 290.0).abs() < 0.1 && (area.bottom - 300.0).abs() < 0.1, "{area:?}");
        assert!(sync.place_of("other.tex", 1).is_none());
        // One inch from the left, and two from the top.
        let moved = SAMPLE.replace("Content:", "X Offset:4736287\nY Offset:9472573\nContent:");
        let sync = SyncTex::parse(&moved, Path::new("/home/me/doc"));
        let (_, there) = sync.place_of("parts/two.tex", 3).unwrap();
        assert!((there.left - area.left - 72.0).abs() < 0.1 && (there.top - area.top - 144.0).abs() < 0.1, "{there:?}");
        assert_eq!(sync.source_at(0, 290.0 + 72.0, 295.0 + 144.0), Some(("parts/two.tex", 4)));
    }

    #[test]
    fn survives_broken_data() {
        for text in ["", "{x\n(1\n)\n]\n)", "é\n(1,2:3\ng1", "Input:x:y\nInput:1"] {
            assert!(SyncTex::parse(text, Path::new("/")).source_at(0, 1.0, 1.0).is_none());
        }
    }
}
