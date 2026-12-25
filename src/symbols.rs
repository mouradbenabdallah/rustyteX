// The list of math symbols, search by name, and recognition of drawn symbols.

use std::sync::OnceLock;

use eframe::egui::{pos2, Pos2};

use crate::lang;
use crate::search::{folded, fuzzy};

const POINTS: usize = 48;

pub struct Symbol {
    pub category: &'static str,
    pub command: &'static str,
    pub glyph: &'static str,
    /// Other names for finding it. The language files have those of other languages.
    pub words: &'static str,
    /// Needs the amssymb package.
    pub ams: bool,
    /// Points along the lines of the symbol, in a box from 0 to 1.
    shape: Vec<Pos2>,
}

pub fn all() -> &'static [Symbol] {
    static SYMBOLS: OnceLock<Vec<Symbol>> = OnceLock::new();
    SYMBOLS.get_or_init(|| {
        let shapes = include_bytes!("../assets/symbols/shapes.bin").chunks_exact(POINTS * 2);
        let point = |p: &[u8; 2]| pos2(p[0] as f32 / 255.0, p[1] as f32 / 255.0);
        include_str!("../assets/symbols/symbols.tsv")
            .lines()
            .zip(shapes)
            .filter_map(|(line, shape)| {
                let mut fields = line.split('\t');
                Some(Symbol {
                    category: fields.next()?,
                    command: fields.next()?,
                    glyph: fields.next()?,
                    words: fields.next()?,
                    ams: fields.next() == Some("ams"),
                    shape: shape.as_chunks::<2>().0.iter().map(point).collect(),
                })
            })
            .collect()
    })
}

pub fn search(query: &str) -> Vec<&'static Symbol> {
    let query = folded(query.trim().trim_start_matches('\\'));
    // At the start of a word.
    let inside = format!(" {query}");
    let named = |words: &str| format!(" {}", folded(words)).contains(&inside);
    let score = |s: &Symbol| {
        let command = s.command[1..].to_lowercase();
        if command.starts_with(&query) {
            Some(command.len())
        } else if named(s.words) || named(lang::name(s.words)) {
            Some(1000 + s.words.len())
        } else if named(s.category) || named(lang::name(s.category)) {
            Some(5000)
        } else {
            fuzzy(&command, &query).map(|n| 10_000 + n)
        }
    };
    let mut found: Vec<_> = all().iter().filter_map(|s| Some((score(s)?, s))).collect();
    if found.iter().any(|(n, _)| *n < 10_000) {
        found.retain(|(n, _)| *n < 10_000);
    }
    found.sort_by_key(|(n, _)| *n);
    found.into_iter().map(|(_, s)| s).collect()
}

/// Evenly spaced points along the strokes, moved and scaled like the stored shapes.
fn normalize(strokes: &[Vec<Pos2>]) -> Option<Vec<Pos2>> {
    let lines = || strokes.iter().flat_map(|s| s.windows(2).map(|w| (w[0], w[1])));
    let length: f32 = lines().map(|(a, b)| a.distance(b)).sum();
    let mut points: Vec<Pos2> = strokes.iter().filter_map(|s| s.first().copied()).collect();
    if length > 1.0 {
        let step = length / (POINTS as f32 * 1.5);
        let mut left = 0.0;
        for (a, b) in lines() {
            let part = a.distance(b);
            while left < part {
                points.push(a.lerp(b, left / part));
                left += step;
            }
            left -= part;
        }
    }
    let min = points.iter().copied().reduce(Pos2::min)?;
    let max = points.iter().copied().reduce(Pos2::max)?;
    let size = (max - min).max_elem().max(1.0);
    let center = min + (max - min) / 2.0;
    Some(points.into_iter().map(|p| pos2(0.5, 0.5) + (p - center) / size).collect())
}

/// Average distance from each point to the other shape. The worst points count more.
fn distance(from: &[Pos2], to: &[Pos2]) -> f32 {
    let nearest = |p: &Pos2| to.iter().map(|q| p.distance_sq(*q)).fold(f32::MAX, f32::min).sqrt();
    let all: Vec<f32> = from.iter().map(nearest).collect();
    let average = all.iter().sum::<f32>() / all.len() as f32;
    average + 0.35 * all.iter().copied().fold(0.0, f32::max)
}

/// The symbols that look most like a drawing, best first.
pub fn recognize(strokes: &[Vec<Pos2>]) -> Vec<&'static Symbol> {
    let Some(drawn) = normalize(strokes) else {
        return Vec::new();
    };
    let mut found: Vec<_> = all().iter().map(|s| (distance(&drawn, &s.shape) + distance(&s.shape, &drawn), s)).collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().take(12).map(|(_, s)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(list: Vec<&Symbol>) -> Vec<&str> {
        list.into_iter().map(|s| s.command).collect()
    }

    #[test]
    fn list_and_shapes_belong_together() {
        assert!(all().len() > 200);
        assert_eq!(include_bytes!("../assets/symbols/shapes.bin").len(), all().len() * POINTS * 2);
        assert!(all().iter().all(|s| s.command.starts_with('\\') && s.shape.len() == POINTS));
    }

    #[test]
    fn finds_by_command_and_meaning() {
        assert_eq!(commands(search("\\alp"))[0], "\\alpha");
        assert!(commands(search("integral")).contains(&"\\int"));
        assert!(commands(search("implies")).contains(&"\\Rightarrow"));
        assert!(search("qqqq").is_empty());
    }

    #[test]
    fn finds_by_french_names() {
        lang::choose("fr");
        for (query, command) in [("intégrale", "\\int"), ("integrale", "\\int"), ("pour tout", "\\forall"), ("Flèche", "\\mapsto")] {
            assert!(commands(search(query)).contains(&command), "{query}");
        }
        assert!(commands(search("implies")).contains(&"\\Rightarrow"), "English names work, too");
    }

    #[test]
    fn recognizes_drawings() {
        let line = |points: &[(f32, f32)]| points.iter().map(|(x, y)| pos2(*x, *y)).collect::<Vec<_>>();
        let sum = [line(&[(90.0, 22.0), (88.0, 5.0), (8.0, 6.0), (50.0, 52.0), (6.0, 101.0), (91.0, 99.0), (95.0, 82.0)])];
        assert!(commands(recognize(&sum))[..4].contains(&"\\sum"), "{:?}", commands(recognize(&sum)));
        let arrow = [line(&[(0.0, 50.0), (120.0, 52.0)]), line(&[(95.0, 32.0), (121.0, 51.0), (97.0, 73.0)])];
        assert!(commands(recognize(&arrow))[..5].contains(&"\\rightarrow"), "{:?}", commands(recognize(&arrow)));
        let forall = [line(&[(0.0, 0.0), (45.0, 100.0), (88.0, 2.0)]), line(&[(20.0, 42.0), (70.0, 41.0)])];
        assert!(commands(recognize(&forall))[..3].contains(&"\\forall"), "{:?}", commands(recognize(&forall)));
        let infinity: Vec<_> =
            (0..=60).map(|i| i as f32 / 60.0 * std::f32::consts::TAU).map(|t| pos2(60.0 * t.sin(), 25.0 * (2.0 * t).sin())).collect();
        assert!(commands(recognize(std::slice::from_ref(&infinity)))[..3].contains(&"\\infty"), "{:?}", commands(recognize(&[infinity])));
        assert!(recognize(&[]).is_empty());
        assert_eq!(recognize(&[line(&[(5.0, 5.0)])]).len(), 12, "a dot must not crash");
    }
}
