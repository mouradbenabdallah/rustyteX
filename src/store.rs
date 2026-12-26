// Writing files so that a crash, a full disk or another program never costs the user text.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::lang;

/// Why something did not work, in simple words that continue a sentence.
pub fn reason(e: &io::Error) -> String {
    const IN_USE: &str = later!("another program is using it. Close it there, then try again");
    const FULL: &str = later!("the disk is full. Make some room, then try again");
    const FORBIDDEN: &str = later!("the system does not allow it. The file or its folder may be write-protected");
    const PROTECTED: &str = later!("the disk is write-protected");
    const BAD_NAME: &str = later!("the name has a character that is not allowed there");
    const TOO_LONG: &str = later!("its path is too long. Move the project to a folder with a shorter one");
    const GONE: &str = later!("it is not there any more");
    const AWAY: &str = later!("the drive or the network folder is not connected");
    const CLOUD: &str = later!("it is still in the cloud. Go online and start OneDrive, then try again");
    const DEFECT: &str = later!("the disk has an error in this place. Copy your work to another disk soon");
    const BLOCKED: &str = later!("Windows or the virus scanner blocks it");
    const NO_MEMORY: &str = later!("there is not enough memory. Close other programs, then try again");
    let known = match e.raw_os_error().filter(|_| cfg!(windows)) {
        Some(32 | 33) => IN_USE,
        Some(39 | 112) => FULL,
        Some(19) => PROTECTED,
        Some(123) => BAD_NAME,
        Some(111 | 206) => TOO_LONG,
        Some(15 | 21 | 51 | 53 | 55 | 59 | 64 | 67 | 1167 | 1222 | 1231) => AWAY,
        Some(362 | 377..=398 | 404 | 426) => CLOUD,
        Some(23 | 1117 | 1392 | 1393) => DEFECT,
        Some(225 | 226 | 1260 | 4551) => BLOCKED,
        Some(8 | 14 | 1450 | 1455) => NO_MEMORY,
        _ => match e.kind() {
            ErrorKind::PermissionDenied => FORBIDDEN,
            ErrorKind::NotFound | ErrorKind::NotADirectory => GONE,
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => FULL,
            ErrorKind::ReadOnlyFilesystem => PROTECTED,
            ErrorKind::InvalidFilename => TOO_LONG,
            ErrorKind::ResourceBusy | ErrorKind::ExecutableFileBusy => IN_USE,
            ErrorKind::OutOfMemory => NO_MEMORY,
            ErrorKind::ConnectionRefused => later!("nobody answers there"),
            ErrorKind::TimedOut => later!("it took too long"),
            ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable | ErrorKind::NetworkDown => later!("there is no connection"),
            ErrorKind::AddrInUse => later!("another program already uses this port"),
            _ => return e.to_string(),
        },
    };
    lang::text(known).to_owned()
}

/// Whether another program has the file open.
fn in_use(e: &io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33))
}

/// Tries again for a moment if another program has the file open. Virus scanners and OneDrive look
/// at every new file, but not for long.
pub fn patiently<T>(mut work: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..5 {
        match work() {
            Err(e) if in_use(&e) => std::thread::sleep(Duration::from_millis(25)),
            result => return result,
        }
    }
    work()
}

/// Replaces a file as a whole: it has either the old or the new content, even if the computer
/// stops in the middle.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    patiently(|| {
        let finish = |new: &Path, path: &Path| {
            // A program that reads the file, such as a virus scanner, can forbid replacing it.
            fs::rename(new, path).or_else(|_| fs::write(path, bytes))
        };
        match create(path, |file| file.write_all(bytes), finish) {
            // The file may be changed, but the folder may not.
            Err(e) if e.kind() == ErrorKind::PermissionDenied && path.is_file() => fs::write(path, bytes),
            result => result,
        }
    })
}

/// The same for content that is made piece by piece.
pub fn write_with(path: &Path, fill: impl FnMut(&mut File) -> io::Result<()>) -> io::Result<()> {
    create(path, fill, |new, path| patiently(|| fs::rename(new, path)))
}

fn create(
    path: &Path,
    mut fill: impl FnMut(&mut File) -> io::Result<()>,
    finish: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    // A link stays a link, and the file it points to changes.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let old = match OpenOptions::new().write(true).open(path) {
        Ok(file) => Some(file.metadata()?.permissions()),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        // Read-only or used by another program.
        Err(e) => return Err(e),
    };
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?.to_string_lossy();
    // The dot hides it from the file list, from ZIP files and from shared projects.
    let new = path.with_file_name(format!(".{name}.{}.new", std::process::id()));
    let mut file = File::create(&new)?;
    let result = fill(&mut file).and_then(|_| file.sync_data());
    drop(file);
    let result = result.and_then(|_| {
        if let Some(permissions) = old {
            let _ = fs::set_permissions(&new, permissions);
        }
        finish(&new, path)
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
    result.unwrap_or_else(|_| Err(t!("This file is damaged.").into()))
}

/// Opens a folder in the file manager of the computer.
pub fn show_folder(folder: &Path) -> Result<(), String> {
    let program = if cfg!(windows) {
        match std::env::var_os("SystemRoot") {
            Some(root) => PathBuf::from(root).join("explorer.exe"),
            None => PathBuf::from("explorer.exe"),
        }
    } else if cfg!(target_os = "macos") {
        PathBuf::from("open")
    } else {
        PathBuf::from("xdg-open")
    };
    let started = crate::compile::quiet_command(&program).arg(folder).spawn();
    let mut child =
        started.map_err(|e| t!("Could not open the folder {folder}: {reason}.", folder = folder.display(), reason = reason(&e)))?;
    std::thread::spawn(move || child.wait());
    Ok(())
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
        assert!(write_with(&path, |file| file.write_all(b"half").and(Err(ErrorKind::StorageFull.into()))).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"four", "a file that could not be finished replaces nothing");
        write_with(&path, |file| file.write_all(b"five")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"five");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "nothing is left behind");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn reasons_are_in_simple_words() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-reasons");
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(reason(&fs::read(dir.join("a.tex")).unwrap_err()), "it is not there any more");
        assert!(reason(&ErrorKind::StorageFull.into()).starts_with("the disk is full"));
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let path = dir.join("open.pdf");
            fs::write(&path, "old").unwrap();
            // Like Adobe Reader, which nobody may disturb while it shows a file.
            let reader = OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
            assert!(reason(&write(&path, b"new").unwrap_err()).starts_with("another program is using it"));
            assert_eq!(fs::read(&path).unwrap(), b"old");
            // Like a virus scanner, which is finished in a moment.
            let mut reader = Some(reader);
            let mut tries = 0;
            let result = patiently(|| {
                tries += 1;
                if tries == 4 {
                    reader = None;
                }
                fs::write(&path, b"new")
            });
            assert!(result.is_ok() && tries == 4, "{result:?} after {tries} tries");
            assert!(reason(&fs::write(dir.join("a?.tex"), "x").unwrap_err()).contains("character"));
            assert!(reason(&fs::read(&dir).unwrap_err()).contains("does not allow"));
        }
        let _ = fs::remove_dir_all(dir);
    }
}
