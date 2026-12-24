// Writing files so that a crash, a full disk or another program never costs the user text.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Replaces a file as a whole: it has either the old or the new content, even if the computer
/// stops in the middle.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // A link stays a link, and the file it points to changes.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let old = match OpenOptions::new().write(true).open(path) {
        Ok(file) => Some(file.metadata()?.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        // Read-only or used by another program.
        Err(e) => return Err(e),
    };
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_string_lossy();
    // The dot hides it from the file list, from ZIP files and from shared projects.
    let new = path.with_file_name(format!(".{name}.{}.new", std::process::id()));
    let mut file = match File::create(&new) {
        Ok(file) => file,
        // The file may be changed, but the folder may not.
        Err(e) if old.is_some() && e.kind() == io::ErrorKind::PermissionDenied => return fs::write(path, bytes),
        Err(e) => return Err(e),
    };
    let result = file.write_all(bytes).and_then(|_| file.sync_data());
    drop(file);
    if let Err(e) = result {
        let _ = fs::remove_file(&new);
        return Err(e);
    }
    if let Some(permissions) = old {
        let _ = fs::set_permissions(&new, permissions);
    }
    let result = fs::rename(&new, path).or_else(|_| {
        // A program that reads the file, such as a virus scanner, can forbid replacing it.
        fs::write(path, bytes)
    });
    let _ = fs::remove_file(&new);
    result
}

/// Where copies are kept of text that could not be saved in its place.
pub fn recovery_folder() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(std::env::temp_dir().join(format!("rustytex-recovered-{}", std::process::id())));
    }
    Some(crate::compile::personal_tree()?.with_file_name("recovered"))
}

/// Keeps a copy of a file of a project. `kind` tells copies of the same file apart.
pub fn rescue(root: &Path, rel: &str, kind: &str, bytes: &[u8]) -> Option<PathBuf> {
    let folder = recovery_folder()?;
    fs::create_dir_all(&folder).ok()?;
    let project = root.file_name().unwrap_or_default().to_string_lossy();
    let name = format!("{project}-{rel}").replace(['/', '\\', ':'], "-");
    let (stem, extension) = name.rsplit_once('.').unwrap_or((&name, "txt"));
    let path = folder.join(format!("{stem}-{kind}.{extension}"));
    write(&path, bytes).ok()?;
    Some(path)
}

/// Notes where the program failed, for a bug report. The message is left out because it can
/// contain text of the document.
pub fn note_crashes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let (Some(folder), Some(at)) = (recovery_folder(), info.location()) {
            let _ = fs::create_dir_all(&folder);
            let _ = fs::write(folder.join("crash.txt"), format!("rustyteX {} failed at {at}\n", env!("CARGO_PKG_VERSION")));
        }
        usual(info);
    }));
}

/// Runs code of a library that may fail on damaged files. A failure becomes an error message.
pub fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    result.unwrap_or_else(|_| Err("This file is damaged.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_replaced_as_a_whole() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-store");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("été.tex");
        write(&path, b"one").unwrap();
        write(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        // A read-only file is not replaced.
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        let root = cfg!(unix) && fs::write(&path, b"two").is_ok();
        assert!(root || write(&path, b"three").is_err());
        assert!(root || fs::read(&path).unwrap() == b"two");
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
        // Somebody reads the file at the same time.
        let reader = File::open(&path).unwrap();
        write(&path, b"four").unwrap();
        drop(reader);
        assert_eq!(fs::read(&path).unwrap(), b"four");
        assert!(write(&dir.join("missing/a.tex"), b"x").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "nothing is left behind");
        let _ = fs::remove_dir_all(dir);
    }
}
