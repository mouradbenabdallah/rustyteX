// Keeps what the last compilation of every document left behind, so that a document opens with its
// pages, and the first compilation is as fast as the others.

use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Says what the files next to it are. Missing while they change.
const STATE: &str = "state";
/// Open as long as somebody uses the folder.
const LOCK: &str = "lock";
/// Has to change with everything that is saved.
const VERSION: &str = concat!("2 ", env!("CARGO_PKG_VERSION"));
/// For so many documents, and so long after the last compilation.
const MOST: usize = 10;
const LONGEST: Duration = Duration::from_secs(60 * 86400);

pub type Stamp = (u64, Option<SystemTime>);

/// The folder of one document.
pub struct Place {
    pub folder: PathBuf,
    _lock: File,
}

/// One line of the saved state.
pub type Row = Vec<String>;

fn home() -> Option<PathBuf> {
    Some(crate::compile::personal_tree()?.with_file_name("builds"))
}

fn lock(folder: &Path) -> Option<File> {
    let file = File::create(folder.join(LOCK)).ok()?;
    // On Linux, a program that is just being started holds the locks of this one for a moment.
    for _ in 0..20 {
        if file.try_lock().is_ok() {
            return Some(file);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

impl Place {
    /// None if another window already has this document open.
    pub fn of(home: &Path, project: &Path, root: &Path) -> Option<Self> {
        let mut hash = DefaultHasher::new();
        (project, root).hash(&mut hash);
        let folder = home.join(format!("{:016x}", hash.finish()));
        fs::create_dir_all(&folder).ok()?;
        Some(Self { _lock: lock(&folder)?, folder })
    }

    pub fn save(&self, project: &Path, root: &Path, rows: Vec<Row>) {
        let mut all = vec![vec![VERSION.to_owned(), name(project), name(root)]];
        all.extend(rows);
        let text: String = all.iter().map(|row| row.iter().map(|f| escape(f)).collect::<Vec<_>>().join("\t") + "\n").collect();
        let _ = crate::store::write(&self.folder.join(STATE), text.as_bytes());
    }

    pub fn load(&self, project: &Path, root: &Path) -> Option<Vec<Row>> {
        let text = fs::read_to_string(self.folder.join(STATE)).ok()?;
        let mut rows = text.lines().map(|line| line.split('\t').map(unescape).collect::<Row>());
        (rows.next()? == [VERSION.to_owned(), name(project), name(root)]).then(|| rows.collect())
    }

    /// The files are about to change.
    pub fn forget(&self) {
        let _ = fs::remove_file(self.folder.join(STATE));
    }
}

/// The folder for all documents. Removes those that were not used for long.
pub fn start() -> Option<PathBuf> {
    let home = home()?;
    let folder = home.clone();
    std::thread::spawn(move || tidy(&folder));
    Some(home)
}

fn tidy(home: &Path) {
    let folders = fs::read_dir(home).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join(LOCK).is_file());
    let used = |p: &PathBuf| fs::metadata(p.join(STATE)).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
    let mut folders: Vec<(SystemTime, PathBuf)> = folders.map(|p| (used(&p), p)).collect();
    folders.sort();
    folders.reverse();
    for (i, (used, folder)) in folders.iter().enumerate() {
        if i >= MOST || used.elapsed().is_ok_and(|age| age > LONGEST) {
            // Not while another window works there.
            if let Some(lock) = lock(folder) {
                drop(lock);
                let _ = fs::remove_dir_all(folder);
            }
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                _ => '\\',
            },
            c => c,
        });
    }
    out
}

pub fn name(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn stamp(stamp: Option<Stamp>) -> [String; 2] {
    let time = stamp.and_then(|(_, t)| t).and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    [stamp.map_or("-".into(), |(len, _)| len.to_string()), time.map_or("-".into(), |t| t.as_nanos().to_string())]
}

pub fn read_stamp(len: &str, time: &str) -> Option<Stamp> {
    let time = time.parse::<u64>().ok().map(|n| UNIX_EPOCH + Duration::from_nanos(n));
    Some((len.parse().ok()?, time))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_documents() {
        let home = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-kept");
        let rows = vec![
            vec!["a\tb\\n".to_owned(), "c\nd".to_owned()],
            stamp(Some((5, Some(UNIX_EPOCH + Duration::from_nanos(123456700))))).to_vec(),
        ];
        for i in 0..MOST + 2 {
            let (project, root) = (home.join(format!("p{i}")), home.join("main.tex"));
            let place = Place::of(&home, &project, &root).unwrap();
            // One window per folder.
            assert!(Place::of(&home, &project, &root).is_none());
            place.save(&project, &root, rows.clone());
            assert_eq!(place.load(&project, &root).unwrap(), rows);
            assert!(place.load(&project, &home).is_none());
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(read_stamp(&rows[1][0], &rows[1][1]).unwrap().1, Some(UNIX_EPOCH + Duration::from_nanos(123456700)));
        let used = Place::of(&home, &home.join("p0"), &home.join("main.tex")).unwrap();
        tidy(&home);
        assert_eq!(fs::read_dir(&home).unwrap().count(), MOST + 1);
        assert!(used.folder.is_dir());
        used.forget();
        assert!(used.load(&home.join("p0"), &home.join("main.tex")).is_none());
        drop(used);
        let _ = fs::remove_dir_all(home);
    }
}
