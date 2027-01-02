// Spell checking with the bundled English and French dictionaries.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use spellbook::Dictionary;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    /// French when the document loads French, English otherwise.
    Auto,
    English,
    French,
    Off,
}

impl Language {
    pub const ALL: [Self; 4] = [Self::Auto, Self::English, Self::French, Self::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => t!("Match the document"),
            Self::English => t!("English"),
            Self::French => t!("French"),
            Self::Off => t!("Off"),
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::English => "en",
            Self::French => "fr",
            Self::Off => "off",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.code() == code)
    }
}

/// Whether the document asks for French, through babel or polyglossia.
pub fn is_french(source: &str) -> bool {
    let loads = |l: &str| ["babel", "documentclass", "setdefaultlanguage", "setmainlanguage"].iter().any(|n| l.contains(n));
    source.match_indices("french").chain(source.match_indices("francais")).any(|(at, _)| {
        let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = source[at..].find('\n').map_or(source.len(), |i| at + i);
        let line = source[start..end].split('%').next().unwrap_or("");
        (line.contains("french") || line.contains("francais")) && loads(line)
    })
}

fn load(language: Language) -> Option<Dictionary> {
    let (aff, dic) = match language {
        Language::French => (include_str!("../assets/dict/fr.aff"), include_str!("../assets/dict/fr.dic")),
        _ => (include_str!("../assets/dict/en.aff"), include_str!("../assets/dict/en.dic")),
    };
    Dictionary::new(aff, dic).ok()
}

/// Words worth checking in some parts of a text: no numbers and abbreviations.
fn words(text: &str, parts: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for part in parts {
        let base = part.start;
        let part = &text[part];
        let mut start = None;
        for (i, c) in part.char_indices().chain([(part.len(), ' ')]) {
            let inside = c.is_alphanumeric() || (matches!(c, '\'' | '’') && start.is_some());
            match (inside, start) {
                (true, None) => start = Some(i),
                (false, Some(from)) => {
                    let word = part[from..i].trim_end_matches(['\'', '’']);
                    // Parts of addresses, file names and keys: name@example.com, main.tex, Ctrl+S.
                    let joins = |c: Option<char>| c.is_some_and(|c| "@/_+.".contains(c));
                    let mut after = part[i..].chars();
                    let mark = after.next();
                    let joined = joins(part[..from].chars().next_back()) || joins(mark) && after.next().is_some_and(char::is_alphanumeric);
                    let latin = word.chars().all(|c| matches!(c, 'a'..='z' | 'A'..='Z' | 'à'..='ÿ' | 'À'..='Ý' | 'œ' | 'Œ' | '\'' | '’'));
                    let shouting = word.chars().skip(1).any(char::is_uppercase);
                    if latin && !shouting && !joined && word.chars().count() > 1 {
                        out.push(base + from..base + from + word.len());
                    }
                    start = None;
                }
                _ => {}
            }
        }
    }
    out
}

fn words_path() -> Option<PathBuf> {
    Some(crate::project::config_path()?.with_file_name("words.txt"))
}

pub struct Speller {
    language: Language,
    dictionary: Option<Dictionary>,
    loading: Option<Receiver<Option<Dictionary>>>,
    /// Results so far, so every word is looked up once.
    known: HashMap<String, bool>,
    own: HashSet<String>,
}

impl Default for Speller {
    fn default() -> Self {
        let text = if cfg!(test) { None } else { words_path().and_then(|p| fs::read_to_string(p).ok()) };
        let own = text.unwrap_or_default().lines().map(str::to_owned).collect();
        Self { language: Language::Off, dictionary: None, loading: None, known: HashMap::new(), own }
    }
}

impl Speller {
    /// Switches the language. The dictionary loads in the background and then calls `ready`.
    pub fn set_language(&mut self, language: Language, ready: impl FnOnce() + Send + 'static) {
        if language == self.language {
            return;
        }
        self.language = language;
        self.dictionary = None;
        self.loading = None;
        self.known.clear();
        if language != Language::Off {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(load(language));
                ready();
            });
            self.loading = Some(rx);
        }
    }

    /// Receives a loaded dictionary. Returns whether results changed.
    pub fn poll(&mut self) -> bool {
        let Some(dictionary) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return false;
        };
        self.loading = None;
        self.dictionary = dictionary;
        true
    }

    fn is_correct(&mut self, word: &str) -> bool {
        let Some(dictionary) = &self.dictionary else {
            return true;
        };
        if let Some(known) = self.known.get(word) {
            return *known;
        }
        let plain = word.replace('’', "'");
        let accepted = |w: &str| self.own.contains(&w.to_lowercase()) || dictionary.check(w);
        // French elisions such as l'arbre and d'une: check the word after the apostrophe.
        let rest = plain.split_once('\'').map(|(_, rest)| rest).filter(|_| self.language == Language::French);
        let correct = accepted(&plain) || rest.is_some_and(|w| w.chars().count() < 2 || accepted(w));
        self.known.insert(word.to_owned(), correct);
        correct
    }

    /// Byte ranges of the misspelled words in some parts of a text.
    pub fn check(&mut self, text: &str, parts: Vec<Range<usize>>) -> Vec<Range<usize>> {
        if self.dictionary.is_none() {
            return Vec::new();
        }
        words(text, parts).into_iter().filter(|r| !self.is_correct(&text[r.clone()])).collect()
    }

    pub fn suggest(&self, word: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(dictionary) = &self.dictionary {
            dictionary.suggest(&word.replace('’', "'"), &mut out);
        }
        out.truncate(6);
        out
    }

    /// Accepts a word from now on, in all projects.
    pub fn learn(&mut self, word: &str) {
        self.own.insert(word.replace('’', "'").to_lowercase());
        self.known.clear();
        if cfg!(test) {
            return;
        }
        if let Some(path) = words_path() {
            let mut words: Vec<&str> = self.own.iter().map(String::as_str).collect();
            words.sort_unstable();
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = crate::store::write(&path, (words.join("\n") + "\n").as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::prose;

    fn wrong<'a>(speller: &mut Speller, text: &'a str) -> Vec<&'a str> {
        speller.check(text, prose(text)).into_iter().map(|r| &text[r]).collect()
    }

    fn speller(language: Language) -> Speller {
        Speller { language, dictionary: load(language), loading: None, known: HashMap::new(), own: HashSet::new() }
    }

    #[test]
    fn checks_english_text_but_not_latex() {
        let mut s = speller(Language::English);
        let text = "\\usepackage[utf8x, margn=1cm]{amsmth}\\begin{tabular}[tb]{rcc} The quick browwn fox doesn't \\emph{jmup} $abcx$ % commnt\n\\label{fgi} NASA x86 日本";
        assert_eq!(wrong(&mut s, text), ["browwn", "jmup"]);
        assert!(s.suggest("browwn").contains(&"brown".to_owned()));
        s.learn("Browwn");
        assert_eq!(wrong(&mut s, text), ["jmup"]);
    }

    #[test]
    fn templates_have_no_mistakes() {
        let mut english = speller(Language::English);
        let mut french = speller(Language::French);
        let mut found = Vec::new();
        for template in crate::templates::built_in() {
            // Without a name: it would be English in a French template.
            let files = template.files("").unwrap();
            let main = files.iter().find(|(name, _)| name == "main.tex").map(|(_, bytes)| String::from_utf8_lossy(bytes));
            let s = if main.is_some_and(|main| is_french(&main)) { &mut french } else { &mut english };
            for (name, bytes) in files {
                // These have titles and a summary in another language.
                if ["chapters/back-cover.tex", "chapters/bibliography.tex"].contains(&name.as_str()) {
                    continue;
                }
                let text = String::from_utf8(bytes.into_owned()).unwrap_or_default();
                let words = if name.ends_with(".tex") { wrong(s, &text) } else { Vec::new() };
                // The name of a person.
                let words = words.into_iter().filter(|word| *word != "Lamport");
                found.extend(words.map(|word| format!("{}/{name}: {word}", template.id)));
            }
        }
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn skips_addresses_and_file_names() {
        let mut s = speller(Language::English);
        assert_eq!(wrong(&mut s, "Write to abcd@efgh.tn or see main.texx and wwww.abcd.tn/efgh. Press Ctrrl+Zzzz. Mistke."), ["Mistke"]);
        assert_eq!(wrong(&mut s, "Yes/noo. Noo."), ["Noo"]);
    }

    #[test]
    fn checks_french_text() {
        let mut s = speller(Language::French);
        let text = "L’étude de l'algorithme montre qu'une solution éxiste. Aujourd'hui, c'est l'éét.";
        assert_eq!(wrong(&mut s, text), ["éxiste", "l'éét"]);
    }

    #[test]
    fn detects_the_language() {
        assert!(is_french("\\usepackage[french]{babel}"));
        assert!(is_french("\\usepackage[frenchb]{babel}"));
        assert!(is_french("\\usepackage[francais]{babel}"));
        assert!(is_french("\\documentclass[french]{report}"));
        assert!(is_french("\\setmainlanguage{french}"));
        assert!(is_french("\\setdefaultlanguage{french}"));
        assert!(!is_french("% \\usepackage[french]{babel}\nThe french babel"[..30].trim()));
        assert!(!is_french("% \\usepackage[french]{babel}\n\\usepackage[english]{babel}"));
        assert!(is_french("% comment french\n\\usepackage[french]{babel}"));
        assert!(!is_french("We speak french."));
    }
}
