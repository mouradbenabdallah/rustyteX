// Templates for new projects. Each one is a folder: the ones in assets/templates are part of the app,
// and everybody can have more of their own.

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

use crate::project::{self, latex_escape};
use crate::store::reason;

type File = (&'static str, &'static [u8]);

/// The folders in assets/templates with their files. build.rs makes this list.
static BUILT_IN: &[(&str, &[File])] = include!(concat!(env!("OUT_DIR"), "/templates.rs"));

/// The name of the template and its place in the list: "name: Letter" and "order: 120".
const ABOUT: &str = "template.txt";
/// A small picture of the first page.
const PREVIEW: &str = "preview.png";
/// Nobody wants a copy of the whole disk because of a wrong folder.
const MOST_FILES: usize = 500;

/// Names of files and what is in them.
pub type Contents = Vec<(String, Cow<'static, [u8]>)>;

#[derive(Clone)]
pub struct Template {
    /// The name of its folder.
    pub id: String,
    pub name: String,
    order: u32,
    files: Files,
}

#[derive(Clone)]
enum Files {
    BuiltIn(&'static [File]),
    Folder(PathBuf),
}

/// Every template: first those of the app, then the user's own.
pub fn all() -> Vec<Template> {
    let mut templates = built_in();
    if !cfg!(test) {
        templates.extend(own_folder().map(|folder| own(&folder)).unwrap_or_default());
    }
    templates
}

pub fn built_in() -> Vec<Template> {
    let mut templates: Vec<Template> = BUILT_IN.iter().map(|(id, files)| Template::new(id, Files::BuiltIn(files))).collect();
    templates.sort_by_key(|t| t.order);
    templates
}

/// A template of the app, by the name of its folder.
pub fn find(id: &str) -> Option<Template> {
    built_in().into_iter().find(|t| t.id == id)
}

fn own(folder: &Path) -> Vec<Template> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut templates: Vec<Template> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir() && !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| Template::new(&entry.file_name().to_string_lossy(), Files::Folder(entry.path())))
        .filter(|template| template.names().iter().any(|name| project::is_tex(name)))
        .collect();
    templates.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    templates
}

fn own_folder() -> Option<PathBuf> {
    Some(project::config_path()?.with_file_name("templates"))
}

fn help() -> String {
    let lines = [
        t!("Every folder in here is a template of your own."),
        "",
        t!("1. Make a folder, for example “My university”."),
        t!("2. Put a document into it: main.tex, the chapters, the logo and so on."),
        t!("3. Write @TITLE@ where the name of the project belongs."),
        t!("4. If you like, add a picture of the first page with the name preview.png."),
        "",
        t!("The template is then under File > New project in rustyteX."),
        "",
    ];
    lines.join("\r\n")
}

/// The folder for the user's own templates, with a note that says what to do there.
pub fn prepare_own_folder() -> Result<PathBuf, String> {
    let folder = own_folder().ok_or(t!("There is no place for your own templates."))?;
    let failed = |e| t!("Could not create the folder {folder}: {reason}.", folder = folder.display(), reason = reason(&e));
    fs::create_dir_all(&folder).map_err(failed)?;
    let note = folder.join("README.txt");
    if !note.exists() {
        fs::write(note, help()).map_err(failed)?;
    }
    Ok(folder)
}

impl Template {
    fn new(id: &str, files: Files) -> Self {
        let mut template = Self { id: id.to_owned(), name: id.to_owned(), order: u32::MAX, files };
        let about = template.read(ABOUT).unwrap_or_default();
        for (key, value) in String::from_utf8_lossy(&about).lines().filter_map(|line| line.split_once(':')) {
            match (key.trim(), value.trim()) {
                ("name", name) if !name.is_empty() => template.name = name.to_owned(),
                ("order", order) => template.order = order.parse().unwrap_or(u32::MAX),
                _ => {}
            }
        }
        template
    }

    pub fn preview(&self) -> Option<Cow<'static, [u8]>> {
        self.read(PREVIEW)
    }

    /// The names of the files that a new project gets.
    fn names(&self) -> Vec<String> {
        let mut names = match &self.files {
            Files::BuiltIn(files) => files.iter().map(|(name, _)| (*name).to_owned()).collect(),
            Files::Folder(folder) => {
                let mut names = Vec::new();
                collect(folder, "", &mut names);
                names
            }
        };
        names.retain(|name| name != ABOUT && name != PREVIEW);
        names
    }

    fn read(&self, name: &str) -> Option<Cow<'static, [u8]>> {
        match &self.files {
            Files::BuiltIn(files) => files.iter().find(|(other, _)| *other == name).map(|(_, bytes)| Cow::Borrowed(*bytes)),
            Files::Folder(folder) => fs::read(folder.join(name)).ok().map(Cow::Owned),
        }
    }

    /// Copies the files into the folder of a new project.
    pub fn create(&self, folder: &Path, title: &str) -> Result<(), String> {
        let failed = |path: &Path, e: std::io::Error| t!("Could not create {path}: {reason}.", path = path.display(), reason = reason(&e));
        fs::create_dir_all(folder).map_err(|e| failed(folder, e))?;
        for (name, bytes) in self.files(title)? {
            let path = folder.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| failed(parent, e))?;
            }
            fs::write(&path, bytes).map_err(|e| failed(&path, e))?;
        }
        Ok(())
    }

    /// The files of a project with this title.
    pub fn files(&self, title: &str) -> Result<Contents, String> {
        let title = latex_escape(title);
        let file = |name: String| {
            let bytes = self
                .read(&name)
                .ok_or_else(|| t!("The file {name} of the template {template} cannot be read.", name, template = self.name))?;
            let filled = match std::str::from_utf8(&bytes) {
                Ok(text) if project::is_text(&name) && text.contains("@TITLE@") => Some(text.replace("@TITLE@", &title)),
                _ => None,
            };
            Ok((name, filled.map_or(bytes, |text| Cow::Owned(text.into_bytes()))))
        };
        self.names().into_iter().map(file).collect()
    }
}

/// All files below a folder, without links and without what LaTeX left there.
fn collect(folder: &Path, inside: &str, names: &mut Vec<String>) {
    let mut entries: Vec<_> = fs::read_dir(folder.join(inside)).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let (Ok(kind), name) = (entry.file_type(), entry.file_name().to_string_lossy().into_owned()) else {
            continue;
        };
        let path = if inside.is_empty() { name.clone() } else { format!("{inside}/{name}") };
        if names.len() >= MOST_FILES || kind.is_symlink() || project::is_ignored(&name, kind.is_dir()) {
            continue;
        }
        if kind.is_dir() {
            collect(folder, &path, names);
        } else {
            names.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_is_a_template() {
        let templates = built_in();
        assert_eq!(templates.first().map(|t| t.name.as_str()), Some("Blank"));
        for template in &templates {
            let files = template.files("My Project").unwrap();
            let main = files.iter().find(|(name, _)| name == "main.tex").unwrap_or_else(|| panic!("{} has no main.tex", template.id));
            let main = std::str::from_utf8(&main.1).unwrap();
            for part in ["\\documentclass", "\\begin{document}", "\\end{document}", "My Project"] {
                assert!(main.contains(part), "main.tex of {} has no {part}", template.id);
            }
            assert!(files.iter().all(|(_, bytes)| !String::from_utf8_lossy(bytes).contains("@TITLE@")));
            assert!(
                template.name != template.id && template.order != u32::MAX,
                "{} needs a template.txt with a name and an order",
                template.id
            );
            let picture = template.preview().and_then(|bytes| image::load_from_memory(&bytes).ok());
            let picture = picture.unwrap_or_else(|| panic!("{} needs a picture. See assets/templates/README.md", template.id));
            assert!(
                (200..=600).contains(&picture.width()),
                "preview.png of {} is {} pixels wide, but should be 280",
                template.id,
                picture.width()
            );
        }
    }

    #[test]
    fn folders_of_the_user_are_templates_too() {
        let base = project::unique_dir(&std::env::temp_dir(), "rustytex-templates");
        let folder = base.join("My university");
        fs::create_dir_all(folder.join("chapters")).unwrap();
        fs::create_dir_all(base.join("no template")).unwrap();
        fs::write(folder.join("main.tex"), "\\title{@TITLE@}").unwrap();
        fs::write(folder.join("main.aux"), "left over").unwrap();
        fs::write(folder.join("chapters/one.tex"), "One").unwrap();
        fs::write(folder.join("logo.png"), b"\x89PNG @TITLE@ \xff").unwrap();
        let found = own(&base);
        assert_eq!(found.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["My university"]);
        assert!(found[0].preview().is_none());
        fs::write(folder.join(ABOUT), "name: ENSI, final report\r\norder: 3\r\n").unwrap();
        let template = own(&base).remove(0);
        assert_eq!((template.name.as_str(), template.order), ("ENSI, final report", 3));
        let project = base.join("new");
        template.create(&project, "R&D").unwrap();
        assert_eq!(fs::read_to_string(project.join("main.tex")).unwrap(), "\\title{R\\&D}");
        assert_eq!(fs::read(project.join("logo.png")).unwrap(), b"\x89PNG @TITLE@ \xff");
        let mut names = Vec::new();
        collect(&project, "", &mut names);
        assert_eq!(names, ["chapters/one.tex", "logo.png", "main.tex"]);
        let _ = fs::remove_dir_all(base);
    }
}
