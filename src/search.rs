// Finding and replacing text.

use std::ops::Range;

/// Byte ranges of all matches, from left to right and without overlaps.
pub fn find_all(text: &str, query: &str, match_case: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    if match_case {
        return text.match_indices(query).map(|(i, m)| i..i + m.len()).collect();
    }
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let query: Vec<char> = query.chars().map(fold).collect();
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut free_from = 0;
    for (start, first) in text.char_indices() {
        if start < free_from || fold(first) != query[0] {
            continue;
        }
        let mut end = start;
        let mut rest = text[start..].chars();
        let matches = query.iter().all(|q| {
            rest.next().is_some_and(|c| {
                end += c.len_utf8();
                fold(c) == *q
            })
        });
        if matches {
            out.push(start..end);
            free_from = end;
        }
    }
    out
}

pub fn replace_all(text: &str, query: &str, with: &str, match_case: bool) -> (String, usize) {
    let matches = find_all(text, query, match_case);
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for m in &matches {
        out.push_str(&text[from..m.start]);
        out.push_str(with);
        from = m.end;
    }
    out.push_str(&text[from..]);
    (out, matches.len())
}

/// The small letter without its accent, because not everybody types them in a search field.
fn plain(c: char) -> char {
    match c {
        'à' | 'â' | 'ä' | 'á' | 'ã' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' | 'í' => 'i',
        'ô' | 'ö' | 'ó' | 'õ' => 'o',
        'ù' | 'û' | 'ü' | 'ú' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        '’' => '\'',
        _ => c,
    }
}

/// The text in small letters without accents, for comparing.
pub fn folded(text: &str) -> String {
    text.to_lowercase().chars().map(plain).collect()
}

/// How well `query` matches `text` when its letters may be spread out. Lower is better.
pub fn fuzzy(text: &str, query: &str) -> Option<usize> {
    let text: Vec<char> = text.to_lowercase().chars().map(plain).collect();
    let mut score = 0;
    let mut at = 0;
    for q in query.to_lowercase().chars().filter(|c| !c.is_whitespace()).map(plain) {
        let step = text[at..].iter().position(|c| *c == q)?;
        // Skipping letters costs little at the start of a word and more inside one.
        let word_start = at + step == 0 || !text[at + step - 1].is_alphanumeric();
        score += if step == 0 {
            0
        } else if word_start {
            2
        } else {
            8 + step
        };
        at += step + 1;
    }
    Some(score * 100 + text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_without_overlap_and_ignores_case() {
        assert_eq!(find_all("aaaa", "aa", true), [0..2, 2..4]);
        assert_eq!(find_all("Été, été", "été", false), [0..5, 7..12]);
        assert_eq!(find_all("Abc abc", "abc", true), vec![Range { start: 4, end: 7 }]);
        assert!(find_all("abc", "", false).is_empty());
        assert!(find_all("ab", "abc", false).is_empty());
    }

    #[test]
    fn replaces_all_matches() {
        assert_eq!(replace_all("One one", "one", "two", false), ("two two".into(), 2));
        assert_eq!(replace_all("a.a", "a", "aa", true), ("aa.aa".into(), 2));
        assert_eq!(replace_all("é", "x", "y", false), ("é".into(), 0));
    }

    #[test]
    fn fuzzy_prefers_word_starts() {
        assert!(fuzzy("Export PDF", "ep").unwrap() < fuzzy("Open preferences", "ep").unwrap());
        assert!(fuzzy("Export PDF", "xyz").is_none());
        assert!(fuzzy("main.tex", "").is_some());
        assert!(fuzzy("Afficher l’aperçu", "l'apercu").is_some() && fuzzy("Resume", "résumé").is_some());
    }
}
