// Importing and exporting projects as ZIP files.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};

use zip::read::ZipFile;
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::project::{is_ignored, sanitize_project_name, unique_dir};
use crate::store::{patiently, reason, write_with};

const LARGEST_IMPORT: u64 = 600 << 20;
const LARGEST_EXPORT: u64 = 2 << 30;
const MOST_FILES: usize = 5000;
fn damaged() -> String {
    t!("it is damaged or incomplete. Download it again").to_owned()
}

/// Unpacks a ZIP file into a new folder in `workspace`. Returns the folder of the project, and how
/// many files got another name.
pub fn import(zip: &Path, workspace: &Path) -> Result<(PathBuf, usize), String> {
    let name = zip.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let failed = |why: String| t!("Could not open {name}: {why}.", name, why);
    let mut file = patiently(|| File::open(zip)).map_err(|e| failed(reason(&e)))?;
    let mut start = Vec::new();
    (&file).take(400).read_to_end(&mut start).and_then(|_| file.rewind()).map_err(|e| failed(reason(&e)))?;
    if let Some(other) = disguise(&start) {
        return Err(failed(other.to_owned()));
    }
    let mut archive = ZipArchive::new(file).map_err(|e| failed(explain(&e)))?;
    let stem = zip.file_stem().and_then(|s| s.to_str()).filter(|s| sanitize_project_name(s).is_ok()).unwrap_or(t!("Imported"));
    let create = |dir: &Path| {
        fs::create_dir_all(dir)
            .map_err(|e| t!("Could not create the folder {folder}: {reason}.", folder = dir.display(), reason = reason(&e)))
    };
    create(workspace)?;
    let folder = unique_dir(workspace, stem.trim());
    create(&folder)?;
    match unpack(&mut archive, &folder) {
        Ok(renamed) => {
            // If everything is inside one folder, that is the project.
            let children: Vec<PathBuf> = fs::read_dir(&folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
            match &children[..] {
                [only] if only.is_dir() => Ok((only.clone(), renamed)),
                _ => Ok((folder, renamed)),
            }
        }
        Err(why) => {
            let _ = fs::remove_dir_all(&folder);
            Err(failed(why))
        }
    }
}

/// What a file is that only has the name of a ZIP file.
fn disguise(start: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(start).trim_start_matches(['\u{feff}', ' ', '\r', '\n', '\t']).to_ascii_lowercase();
    match start {
        [] => Some(t!("it is empty. Download it again")),
        _ if start.starts_with(b"Rar!") => Some(t!("it is a RAR file. Unpack it, then open the folder")),
        _ if start.starts_with(b"7z\xbc\xaf\x27\x1c") => Some(t!("it is a 7z file. Unpack it, then open the folder")),
        [0x1f, 0x8b, ..] => Some(t!("it is a GZ file. Unpack it, then open the folder")),
        _ if start.starts_with(b"%PDF") => Some(t!("it is a PDF")),
        _ if text.starts_with("<!doctype") || text.starts_with("<html") => {
            Some(t!("it is a web page. Sign in on the website, then download it again"))
        }
        _ => None,
    }
}

fn explain(e: &ZipError) -> String {
    match e {
        ZipError::Io(e)
            if !matches!(e.kind(), ErrorKind::UnexpectedEof | ErrorKind::InvalidData | ErrorKind::InvalidInput | ErrorKind::Other) =>
        {
            reason(e)
        }
        ZipError::InvalidPassword | ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => {
            t!("it has a password. Unpack it yourself, then open the folder").into()
        }
        ZipError::UnsupportedArchive(_) | ZipError::CompressionMethodNotSupported(_) => {
            t!("it was packed in an unusual way. Unpack it yourself, then open the folder").into()
        }
        _ => damaged(),
    }
}

/// Returns how many files got another name.
fn unpack(archive: &mut ZipArchive<File>, folder: &Path) -> Result<usize, String> {
    let mut left = LARGEST_IMPORT;
    let (mut count, mut renamed) = (0, 0);
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| explain(&e))?;
        let Some((rel, changed)) = place(entry.name_raw(), &entry.name().unwrap_or_default()) else {
            continue;
        };
        count += 1;
        if count > MOST_FILES {
            return Err(t!("it has more than {count} files. Unpack it yourself, then open the folder", count = MOST_FILES));
        }
        let path = folder.join(&rel);
        let failed = |e: io::Error| t!("{name} cannot be saved, because {reason}", name = rel.display(), reason = reason(&e));
        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(failed)?;
            continue;
        }
        renamed += usize::from(changed);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
        let mut out = File::create(&path).map_err(failed)?;
        copy(&mut entry, &mut left, |bytes| out.write_all(bytes).map_err(failed))?;
    }
    if count == 0 {
        return Err(t!("it is empty").into());
    }
    Ok(renamed)
}

/// Unpacks one file. Its stated size may be wrong, so the bytes are counted.
fn copy(entry: &mut ZipFile<File>, left: &mut u64, mut write: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = entry.read(&mut buffer).map_err(|_| damaged())?;
        if read == 0 {
            return Ok(());
        }
        *left = left.checked_sub(read as u64).ok_or(t!("it has more than 600 MB. Unpack it yourself, then open the folder"))?;
        write(&buffer[..read])?;
    }
}

/// Where a file belongs in the project, and whether it needs another name. None for files that point
/// out of the project or are not part of it.
fn place(raw: &[u8], name: &str) -> Option<(PathBuf, bool)> {
    // Macs do not say that their names are in UTF-8, and they write é as e with an accent after it.
    let name = std::str::from_utf8(raw).unwrap_or(name);
    let name = icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(name);
    let mut path = PathBuf::new();
    let mut changed = false;
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." | "__MACOSX" | ".DS_Store" => return None,
            _ => {
                let allowed = allowed_name(part);
                // Git settings and hooks can start programs, and exported projects do not have them
                // either. Windows also takes `.git.` for `.git`.
                if allowed.eq_ignore_ascii_case(".git") {
                    return None;
                }
                changed |= allowed != part;
                path.push(allowed);
            }
        }
    }
    (!path.as_os_str().is_empty()).then_some((path, changed))
}

/// The name of a file or folder, without what Windows does not allow.
fn allowed_name(name: &str) -> String {
    let bad = |c: char| c.is_control() || cfg!(windows) && "<>:\"|?*".contains(c);
    let mut new: String = name.chars().map(|c| if bad(c) { '_' } else { c }).collect();
    if cfg!(windows) {
        new.truncate(new.trim_end_matches(['.', ' ']).len());
        if new.is_empty() || crate::project::is_device(&new) {
            new.insert(0, '_');
        }
    }
    new
}

/// Packs the project. Returns the files that could not be read, with the reasons.
pub fn export(root: &Path, zip: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    collect(root, "", &mut files, 0);
    // The new ZIP file may be in the project, in the place of an older one.
    let old = fs::canonicalize(zip).ok();
    let is_old = |rel: &str| old.is_some() && rel.to_ascii_lowercase().ends_with(".zip") && fs::canonicalize(root.join(rel)).ok() == old;
    files.retain(|(rel, _)| !is_old(rel));
    if files.iter().map(|(_, size)| size).sum::<u64>() > LARGEST_EXPORT {
        return Err(t!("This folder has more than 2 GB of files. Move the document into a folder of its own.").into());
    }
    let mut left_out = Vec::new();
    let result = write_with(zip, |file| {
        left_out.clear();
        let mut writer = ZipWriter::new(file);
        for (rel, _) in &files {
            let mut source = match patiently(|| File::open(root.join(rel))) {
                Ok(source) => source,
                Err(e) => {
                    left_out.push(format!("{rel}: {}", reason(&e)));
                    continue;
                }
            };
            writer.start_file(rel.as_str(), SimpleFileOptions::default().compression_method(method(rel)))?;
            io::copy(&mut source, &mut writer)?;
        }
        writer.finish()?;
        Ok(())
    });
    result.map(|_| left_out).map_err(|e| t!("Could not export the project: {reason}.", reason = reason(&e)))
}

/// Pictures are packed already, and trying it again takes long.
fn method(name: &str) -> CompressionMethod {
    const PACKED: [&str; 10] = ["png", "jpg", "jpeg", "pdf", "gif", "webp", "zip", "docx", "xlsx", "mp4"];
    let extension = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if PACKED.contains(&extension.as_str()) {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    }
}

/// The files of the project and their sizes.
fn collect(root: &Path, rel: &str, out: &mut Vec<(String, u64)>, level: usize) {
    const DEEPEST: usize = 12;
    let mut entries: Vec<_> = fs::read_dir(root.join(rel)).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if is_ignored(&name, kind.is_dir()) {
            continue;
        }
        let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        if kind.is_dir() && level < DEEPEST {
            collect(root, &child, out, level + 1);
        } else if kind.is_file() {
            out.push((child, entry.metadata().map_or(0, |m| m.len())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(name: &str) -> PathBuf {
        let base = unique_dir(&std::env::temp_dir(), &format!("rustytex-zip-{name}"));
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn pack(zip: &Path, files: &[(&str, &[u8])]) {
        let mut writer = ZipWriter::new(File::create(zip).unwrap());
        for (name, bytes) in files {
            writer.start_file(*name, SimpleFileOptions::default()).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn a_project_is_the_same_after_export_and_import() {
        let base = base("both");
        let src = base.join("src");
        fs::create_dir_all(src.join("chapters")).unwrap();
        fs::write(src.join("main.tex"), "\\documentclass{article}").unwrap();
        fs::write(src.join("chapters/été.tex"), "Hello").unwrap();
        fs::write(src.join("plot.png"), [7; 5000]).unwrap();
        fs::write(src.join("main.aux"), "junk").unwrap();
        // Also when the ZIP file is in the project, and when it replaces an older one.
        let out = src.join("out.zip");
        for _ in 0..2 {
            assert_eq!(export(&src, &out).unwrap(), Vec::<String>::new());
        }
        let (folder, renamed) = import(&out, &base.join("space")).unwrap();
        assert_eq!(renamed, 0);
        assert!(folder.join("main.tex").is_file() && !folder.join("main.aux").exists() && !folder.join("out.zip").exists());
        assert_eq!(fs::read_to_string(folder.join("chapters/été.tex")).unwrap(), "Hello");
        assert_eq!(fs::read(folder.join("plot.png")).unwrap(), [7; 5000]);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_hostile_zip_stays_in_its_folder() {
        let base = base("hostile");
        let zip = base.join("a.zip");
        let mut writer = ZipWriter::new(File::create(&zip).unwrap());
        let options = SimpleFileOptions::default();
        let names = [
            "main.tex",
            ".git./config",
            ".git /hooks/post-checkout",
            "../up.tex",
            "/abs.tex",
            "x/../../up2.tex",
            "..\\up3.tex",
            ".git/config",
            "sub/.GIT/hooks/pre-commit",
            "main.tex:hidden",
            "C:/abs2.tex",
        ];
        for name in names {
            writer.start_file(name, options).unwrap();
            writer.write_all(name.as_bytes()).unwrap();
        }
        writer.add_symlink("link.tex", "../../secret.tex", options).unwrap();
        writer.finish().unwrap();
        let space = base.join("space");
        let (folder, _) = import(&zip, &space).unwrap();
        assert_eq!(fs::read_to_string(folder.join("main.tex")).unwrap(), "main.tex");
        assert!(!cfg!(windows) || !folder.join(".git").exists() && !folder.join(".git.").exists());
        assert!(!folder.join(".git").exists() && !folder.join("sub/.GIT").exists());
        assert!(!folder.join("link.tex").symlink_metadata().unwrap().file_type().is_symlink());
        let count = |dir: &Path| fs::read_dir(dir).unwrap().count();
        assert_eq!((count(&base), count(&space)), (2, 1));
        // The second import does not touch the first.
        assert_ne!(import(&zip, &space).unwrap().0, folder);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn says_what_is_wrong_with_a_zip() {
        let base = base("wrong");
        let space = base.join("space");
        let good = base.join("good.zip");
        pack(&good, &[("main.tex", b"Hello, this is a text that takes some room"), ("b.tex", &[b'b'; 3000])]);
        let good = fs::read(&good).unwrap();
        let mut damaged = good.clone();
        damaged[45] ^= 0x55;
        let mut locked = good.clone();
        // The mark for a password, in front of the first file and in the list at the end.
        locked[6] |= 1;
        let list = good.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        locked[list + 8] |= 1;
        for (bytes, expected) in [
            (&b""[..], "it is empty. Download"),
            (b"Rar!\x1a\x07\x01\x00....", "RAR file"),
            (b"7z\xbc\xaf\x27\x1c....", "7z file"),
            (b"\xef\xbb\xbf\r\n<!DOCTYPE html><html>", "web page"),
            (b"%PDF-1.7", "PDF"),
            (b"just some text", "damaged or incomplete"),
            (&good[..good.len() / 2], "damaged or incomplete"),
            (&damaged, "damaged or incomplete"),
            (&locked, "password"),
        ] {
            let zip = base.join("Mon projet.zip");
            fs::write(&zip, bytes).unwrap();
            let message = import(&zip, &space).unwrap_err();
            assert!(message.starts_with("Could not open Mon projet.zip: ") && message.contains(expected), "{expected}: {message}");
            assert!(!space.join("Mon projet").exists(), "{expected}: a folder is left");
        }
        assert!(import(&base.join("gone.zip"), &space).unwrap_err().contains("not there"));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn names_from_other_systems_work() {
        // A Mac writes the accent as a character of its own.
        let place =
            |name: &str| place(name.as_bytes(), "wrong").map(|(path, changed)| (path.to_string_lossy().replace('\\', "/"), changed));
        assert_eq!(place("figures/sche\u{301}ma.png"), Some(("figures/schéma.png".into(), false)));
        assert_eq!(place("chapitres\\un.tex"), Some(("chapitres/un.tex".into(), false)));
        assert_eq!(place("__MACOSX/._main.tex"), None);
        // Not UTF-8, so the name in the old code of Windows counts.
        assert_eq!(super::place(b"\x82t\x82.tex", "été.tex").unwrap().0, Path::new("été.tex"));
        if cfg!(windows) {
            assert_eq!(place("aux/a?.tex"), Some(("_aux/a_.tex".into(), true)));
            assert_eq!(place("Fin. /nul.tex"), Some(("Fin/_nul.tex".into(), true)));
        }
    }

    #[test]
    fn a_file_in_use_is_left_out_of_the_zip() {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let base = base("used");
            let src = base.join("src");
            fs::create_dir_all(&src).unwrap();
            fs::write(src.join("main.tex"), "Hi").unwrap();
            fs::write(src.join("data.csv"), "1,2").unwrap();
            let _excel = File::options().read(true).write(true).share_mode(0).open(src.join("data.csv")).unwrap();
            let left_out = export(&src, &base.join("out.zip")).unwrap();
            assert!(left_out.len() == 1 && left_out[0].starts_with("data.csv: another program"), "{left_out:?}");
            assert!(import(&base.join("out.zip"), &base).unwrap().0.join("main.tex").is_file());
            drop(_excel);
            let _ = fs::remove_dir_all(base);
        }
    }
}
