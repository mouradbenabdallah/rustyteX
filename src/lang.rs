// The language of the app. The code contains the English texts, inside t!("…"). For every other
// language there is one file in assets/lang, where each English text has its translation. A text that
// is missing there stays English. See assets/lang/README.md.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// A text in the language of the app: t!("Open folder") or t!("Inserted {name}", name = file).
macro_rules! t {
    (@value $name:ident) => { &$name as &dyn std::fmt::Display };
    (@value $name:ident = $value:expr) => { &$value as &dyn std::fmt::Display };
    ($text:literal) => { $crate::lang::text($text) };
    ($text:literal, $($name:ident $(= $value:expr)?),+ $(,)?) => {
        $crate::lang::fill($crate::lang::text($text), &[$((stringify!($name), t!(@value $name $(= $value)?))),+])
    };
}

/// A text with a number: tn!("{count} page", "{count} pages", number).
macro_rules! tn {
    ($one:literal, $many:literal, $count:expr) => {{
        let count: usize = $count;
        $crate::lang::fill($crate::lang::plural($one, $many, count), &[("count", &count as &dyn std::fmt::Display)])
    }};
}

/// A text that becomes `lang::text()` where it is shown, for constants.
macro_rules! later {
    ($text:literal) => {
        $text
    };
}

pub struct Language {
    /// As in the settings of the computer: "fr" for fr_TN and fr_FR.
    pub code: &'static str,
    /// How people who speak it call it.
    pub name: &'static str,
    file: &'static str,
    /// Which of the forms in the file belongs to a number.
    form: fn(usize) -> usize,
}

/// The first one is the language of the code.
pub static ALL: [Language; 2] = [
    Language { code: "en", name: "English", file: "", form: |n| usize::from(n != 1) },
    Language { code: "fr", name: "Français", file: include_str!("../assets/lang/fr.po"), form: |n| usize::from(n > 1) },
];

/// The place in `ALL` of the language that is used now.
#[cfg(not(test))]
static NOW: AtomicUsize = AtomicUsize::new(0);

// Tests run at the same time, so each of them has its own language.
#[cfg(test)]
thread_local! {
    static NOW: AtomicUsize = const { AtomicUsize::new(0) };
}

#[cfg(not(test))]
fn now() -> usize {
    NOW.load(Ordering::Relaxed)
}

#[cfg(test)]
fn now() -> usize {
    NOW.with(|now| now.load(Ordering::Relaxed))
}

type Texts = HashMap<String, Vec<String>>;

/// The texts of a language, read when it is used for the first time.
fn texts(language: usize) -> &'static Texts {
    static TEXTS: [OnceLock<Texts>; ALL.len()] = [const { OnceLock::new() }; ALL.len()];
    TEXTS[language].get_or_init(|| {
        read(ALL[language].file).into_iter().filter(|entry| !entry.forms[0].is_empty()).map(|e| (e.text, e.forms)).collect()
    })
}

/// Uses a language from now on. An unknown code means the language of the computer.
pub fn choose(code: &str) {
    let known = |code: &str| ALL.iter().position(|language| code.split(['-', '_', '.']).next() == Some(language.code));
    let language = known(code).or_else(|| known(&system_language()?)).unwrap_or(0);
    #[cfg(not(test))]
    NOW.store(language, Ordering::Relaxed);
    #[cfg(test)]
    NOW.with(|now| now.store(language, Ordering::Relaxed));
}

pub fn code() -> &'static str {
    ALL[now()].code
}

pub fn text(english: &'static str) -> &'static str {
    match now() {
        0 => english,
        language => texts(language).get(english).map_or(english, |forms| &forms[0]),
    }
}

/// For names that are not in the code, such as those of templates.
pub fn name(english: &str) -> &str {
    match now() {
        0 => english,
        language => texts(language).get(english).map_or(english, |forms| &forms[0]),
    }
}

pub fn plural(one: &'static str, many: &'static str, count: usize) -> &'static str {
    let now = now();
    match texts(now).get(one).filter(|_| now > 0) {
        Some(forms) => forms.get((ALL[now].form)(count)).unwrap_or(&forms[0]),
        None => {
            if count == 1 {
                one
            } else {
                many
            }
        }
    }
}

/// Puts the values into the places with their names, such as {name}.
pub fn fill(text: &str, values: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(text.len() + 16 * values.len());
    let mut rest = text;
    while let Some(end) = rest.find('}') {
        // The last one before it, because LaTeX has braces too: \\begin{{name}}
        let start = rest[..end].rfind('{');
        match start.and_then(|start| Some((start, values.iter().find(|(name, _)| *name == &rest[start + 1..end])?.1))) {
            Some((start, value)) => {
                out.push_str(&rest[..start]);
                out.push_str(&value.to_string());
            }
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

/// A number with a few digits after the point, which is a comma in French.
pub fn decimal(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    if code() == "fr" {
        text.replace('.', ",")
    } else {
        text
    }
}

#[cfg(windows)]
fn system_language() -> Option<String> {
    let mut name = [0u16; 85];
    // SAFETY: the function gets the real length of the buffer.
    let length = unsafe { windows_sys::Win32::Globalization::GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    (length > 1).then(|| String::from_utf16_lossy(&name[..length as usize - 1]))
}

#[cfg(not(windows))]
fn system_language() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
}

/// One text of a language file.
struct Entry {
    text: String,
    plural: Option<String>,
    /// The translation, or one for each form of the plural.
    forms: Vec<String>,
}

/// Reads a language file. The format is the one of gettext, for which there are many programs.
fn read(file: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    // Which text the next line belongs to.
    let mut open = "";
    for line in file.lines().map(str::trim) {
        let (key, value) = line.split_once('"').unwrap_or((line, ""));
        let value = unescape(value.strip_suffix('"').unwrap_or(value));
        match key.trim() {
            _ if line.starts_with('#') || line.is_empty() => continue,
            "" => {}
            "msgid" => {
                entries.push(Entry { text: String::new(), plural: None, forms: Vec::new() });
                open = "msgid";
            }
            "msgid_plural" => open = "msgid_plural",
            _ => {
                open = "msgstr";
                if let Some(entry) = entries.last_mut() {
                    entry.forms.push(String::new());
                }
            }
        }
        let Some(entry) = entries.last_mut() else {
            continue;
        };
        match open {
            "msgid" => entry.text += &value,
            "msgid_plural" => *entry.plural.get_or_insert_default() += &value,
            _ => *entry.forms.last_mut().unwrap() += &value,
        }
    }
    // The first entry has no text. It describes the file.
    entries.retain(|entry| !entry.text.is_empty() && !entry.forms.is_empty());
    entries
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// A text in the code, and where it is used.
    struct Used {
        text: String,
        plural: Option<String>,
        files: BTreeSet<String>,
    }

    /// Every text of the app, in the order of the source.
    fn used() -> Vec<Used> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut out: Vec<Used> = Vec::new();
        let mut add = |text: String, plural: Option<String>, file: &str| {
            let place = out.iter().position(|used| used.text == text).unwrap_or_else(|| {
                out.push(Used { text, plural: None, files: BTreeSet::new() });
                out.len() - 1
            });
            out[place].files.insert(file.to_owned());
            if plural.is_some() {
                out[place].plural = plural;
            }
        };
        for path in sources(&root.join("src")) {
            let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            let code = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            let code = code.split("#[cfg(test)]\nmod tests {").next().unwrap();
            let macros = ["t!(", "tn!(", "later!("];
            let mut at: Vec<usize> = macros.iter().flat_map(|name| code.match_indices(name).map(|(i, _)| i)).collect();
            at.sort();
            for at in at.into_iter().filter(|at| !code[..*at].ends_with(|c: char| c.is_alphanumeric() || c == '_')) {
                let several = code[at..].starts_with("tn!(");
                let Some((text, rest)) = literal(&code[at..][code[at..].find('(').unwrap() + 1..]) else {
                    continue;
                };
                let plural = if several { literal(rest.trim_start().strip_prefix(',').unwrap()).map(|(text, _)| text) } else { None };
                add(text, plural, &name);
            }
        }
        for template in crate::templates::built_in() {
            add(template.name, None, &format!("assets/templates/{}", template.id));
        }
        for symbol in crate::symbols::all() {
            for text in [symbol.category, symbol.words].into_iter().filter(|text| !text.is_empty()) {
                add(text.to_owned(), None, "assets/symbols/symbols.tsv");
            }
        }
        out
    }

    /// The source files without tests and without this one.
    fn sources(folder: &Path) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
        paths.sort();
        let left_out = ["tests", "tests.rs", "random_tests.rs", "lang.rs"];
        paths.retain(|path| !left_out.iter().any(|name| path.ends_with(name)));
        paths.into_iter().flat_map(|path| if path.is_dir() { sources(&path) } else { vec![path] }).collect()
    }

    /// The string at the start of the code, and what follows it.
    fn literal(code: &str) -> Option<(String, &str)> {
        let code = code.trim_start().strip_prefix('"')?;
        let mut out = String::new();
        let mut chars = code.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Some((out, &code[i + 1..])),
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    'u' => {
                        let number: String = chars.by_ref().map(|(_, c)| c).skip(1).take_while(|c| *c != '}').collect();
                        out.extend(u32::from_str_radix(&number, 16).ok().and_then(char::from_u32));
                    }
                    '\n' => panic!("Write this text in one line: {out}"),
                    other => out.push(other),
                },
                _ => out.push(c),
            }
        }
        None
    }

    fn quoted(text: &str) -> String {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
    }

    /// The language file with every text of the app, and the translations that there are.
    fn complete(old: &str, used: &[Used]) -> String {
        let old = old.replace("\r\n", "\n");
        let known: HashMap<String, Entry> = read(&old).into_iter().map(|entry| (entry.text.clone(), entry)).collect();
        // The first part describes the file.
        let mut out = old.split("\n\n").next().unwrap().trim_end().to_owned() + "\n";
        let forms = out.split_once("nplurals=").and_then(|(_, n)| n[..1].parse().ok()).unwrap_or(2);
        for used in used {
            let files: Vec<&str> = used.files.iter().map(String::as_str).collect();
            out += &format!("\n#: {}\nmsgid {}\n", files.join(" "), quoted(&used.text));
            let translated = |i: usize| quoted(known.get(&used.text).and_then(|entry| entry.forms.get(i)).map_or("", String::as_str));
            match &used.plural {
                None => out += &format!("msgstr {}\n", translated(0)),
                Some(plural) => {
                    out += &format!("msgid_plural {}\n", quoted(plural));
                    for i in 0..forms {
                        out += &format!("msgstr[{i}] {}\n", translated(i));
                    }
                }
            }
        }
        out
    }

    fn language_files() -> Vec<PathBuf> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/lang");
        let mut paths: Vec<PathBuf> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
        paths.retain(|path| path.extension().is_some_and(|kind| kind == "po" || kind == "pot"));
        paths
    }

    /// Adds new texts of the code to the language files, without a translation, and removes old ones.
    #[test]
    fn language_files_have_every_text() {
        let used = used();
        assert!(used.len() > 500, "only {} texts found", used.len());
        let mut changed = Vec::new();
        for path in language_files() {
            let old = fs::read_to_string(&path).unwrap();
            let new = complete(&old, &used);
            if new != old.replace("\r\n", "\n") {
                fs::write(&path, new).unwrap();
                changed.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
        assert!(
            changed.is_empty(),
            "The texts of the app have changed. Now they are in {} too. Run the test again.",
            changed.join(" and ")
        );
    }

    #[test]
    fn translations_fit_to_the_texts() {
        // {name} and also {document} in a piece of LaTeX.
        let names = |text: &str| -> BTreeSet<String> {
            let parts = text.split('{').skip(1).filter_map(|part| Some(part.split_once('}')?.0.to_owned()));
            parts.filter(|name| name.chars().all(|c| c.is_ascii_lowercase())).collect()
        };
        for language in &ALL[1..] {
            let mut missing = 0;
            for entry in read(language.file) {
                let Entry { text, plural, forms } = entry;
                missing += usize::from(forms[0].is_empty());
                for form in forms.iter().filter(|form| !form.is_empty()) {
                    let places = [Some(text.as_str()), plural.as_deref()].into_iter().flatten().map(&names).collect::<Vec<_>>();
                    assert!(places.contains(&names(form)), "{}: {{…}} differs in\n{text}\n{form}", language.code);
                    let ends = |text: &str| (text.starts_with([' ', '\n']), text.ends_with([' ', '\n']), text.ends_with('…'));
                    assert_eq!(ends(&text), ends(form), "{}: the start or the end differs in\n{text}\n{form}", language.code);
                    // Such texts are divided into a title and an advice.
                    assert!(!text.contains(". ") || form.contains(". "), "{}: should be two sentences\n{text}\n{form}", language.code);
                }
            }
            println!("{}: {missing} texts have no translation", language.name);
        }
    }

    #[test]
    fn texts_change_with_the_language() {
        let file = String::from("main.tex");
        assert_eq!(t!("Save"), "Save");
        assert_eq!(tn!("{count} problem", "{count} problems", 1), "1 problem");
        assert_eq!(tn!("{count} problem", "{count} problems", 0), "0 problems");
        assert_eq!(fill("\\end{{name}} and {name}, not {other} {", &[("name", &file)]), "\\end{main.tex} and main.tex, not {other} {");
        choose("fr_TN.UTF-8");
        assert_eq!((code(), t!("Save")), ("fr", "Enregistrer"));
        assert_eq!(tn!("{count} problem", "{count} problems", 0), "0 problème");
        assert_eq!(tn!("{count} problem", "{count} problems", 2), "2 problèmes");
        assert_eq!((text("not in the file"), name("Letter"), decimal(1.25, 1).as_str()), ("not in the file", "Lettre", "1,2"));
        choose("en-US");
        assert_eq!((code(), t!("Save"), decimal(0.5, 1).as_str()), ("en", "Save", "0.5"));
    }

    #[test]
    fn reads_language_files() {
        let file = "# Comment\nmsgid \"\"\nmsgstr \"\"\n\"Language: xx\\n\"\n\nmsgid \"One\\n\"\n\"two \\\"x\\\"\"\nmsgstr \"Un\\n\"\n\"deux\"\n\n\
                    msgid \"{count} a\"\nmsgid_plural \"{count} b\"\nmsgstr[0] \"{count} c\"\nmsgstr[1] \"{count} d\"\n";
        let entries = read(file);
        assert_eq!(entries.len(), 2);
        assert_eq!((entries[0].text.as_str(), entries[0].forms[0].as_str()), ("One\ntwo \"x\"", "Un\ndeux"));
        assert_eq!((entries[1].plural.as_deref(), entries[1].forms.len()), (Some("{count} b"), 2));
        assert!(read("").is_empty() && read("nonsense \"\nmsgstr").is_empty());
    }
}
