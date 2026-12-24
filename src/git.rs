// Git and GitHub: status, commit, push, pull and clone, through the installed git program.
// Git's own credential manager signs the user in, so passwords never pass through this app.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::compile::quiet_command;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub branch: String,
    /// Commits that are only on this computer, and only on the server.
    pub ahead: usize,
    pub behind: usize,
    /// The branch exists on the server.
    pub published: bool,
    /// Address of the server, if there is one.
    pub remote: Option<String>,
    pub changes: Vec<Change>,
    /// A pull is waiting for the user to fix conflicts.
    pub merging: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub kind: &'static str,
    pub path: String,
}

/// What git knows about a folder.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    NoGit,
    NoRepository,
    Ready(Status),
}

/// Git is not in the PATH of programs that were already running when it was installed.
fn program() -> PathBuf {
    let places = [("ProgramFiles", "Git/cmd/git.exe"), ("LOCALAPPDATA", "Programs/Git/cmd/git.exe")];
    let in_path = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|p| p.join(format!("git{}", std::env::consts::EXE_SUFFIX)).is_file()));
    let known = places.iter().filter_map(|(var, sub)| Some(PathBuf::from(std::env::var_os(var)?).join(sub)));
    known.filter(|_| cfg!(windows) && !in_path).find(|p| p.is_file()).unwrap_or_else(|| "git".into())
}

pub fn installed() -> bool {
    run(&std::env::temp_dir(), &["--version"]).is_ok()
}

fn run(folder: &Path, args: &[&str]) -> Result<String, String> {
    let output = quiet_command(&program())
        .args(["-c", "core.quotepath=off"])
        .args(args)
        .current_dir(folder)
        // Without a terminal, only the credential manager's window can ask for a password.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not start git: {e}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    // Git reports some problems, such as conflicts, on the normal output.
    let all = [output.stderr, output.stdout].map(|b| String::from_utf8_lossy(&b).trim().to_owned());
    Err(all.join("\n").trim().to_owned())
}

/// An address without the password that some people put into it.
fn without_password(address: &str) -> String {
    let hidden = address.split_once("://").filter(|(kind, _)| kind.starts_with("http")).and_then(|(kind, rest)| {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        Some(format!("{kind}://{}/{path}", host.rsplit_once('@')?.1))
    });
    hidden.unwrap_or_else(|| address.to_owned())
}

pub fn state(folder: &Path) -> State {
    if run(folder, &["--version"]).is_err() {
        return State::NoGit;
    }
    let Ok(text) = run(folder, &["status", "--porcelain=v2", "--branch", "--untracked-files=all", "-z", "--", "."]) else {
        return State::NoRepository;
    };
    let mut status = parse_status(&text);
    status.remote = run(folder, &["remote", "get-url", "origin"]).ok().map(|url| without_password(url.trim()));
    status.merging = run(folder, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).is_ok();
    State::Ready(status)
}

/// Reads `git status --porcelain=v2 --branch -z`.
fn parse_status(text: &str) -> Status {
    let mut status = Status::default();
    let mut lines = text.split('\0');
    while let Some(line) = lines.next() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            status.branch = head.to_owned();
        } else if let Some(counts) = line.strip_prefix("# branch.ab ") {
            let mut numbers = counts.split(' ').filter_map(|n| n[1..].parse().ok());
            status.ahead = numbers.next().unwrap_or(0);
            status.behind = numbers.next().unwrap_or(0);
            status.published = true;
        }
        let field = |n: usize| line.splitn(n + 1, ' ').nth(n).unwrap_or("").to_owned();
        let kind = |code: String| match code {
            c if c.contains('A') => "New",
            c if c.contains('D') => "Deleted",
            _ => "Changed",
        };
        let change = match line.split(' ').next() {
            Some("1") => Change { kind: kind(field(1)), path: field(8) },
            Some("2") => {
                lines.next(); // the old name
                Change { kind: "Renamed", path: field(9) }
            }
            Some("u") => Change { kind: "Conflict", path: field(10) },
            Some("?") => Change { kind: "New", path: field(1) },
            _ => continue,
        };
        // Untracked names may contain spaces and have no other fields.
        let path = line.strip_prefix("? ").map_or(change.path, str::to_owned);
        status.changes.push(Change { path, ..change });
    }
    status
}

/// Checks an address typed by the user.
pub fn check_address(address: &str) -> Result<String, String> {
    let address = address.trim();
    let address = if address.starts_with("github.com/") { format!("https://{address}") } else { address.to_owned() };
    let example = "Enter an address such as https://github.com/name/project";
    // The last part becomes the name of a folder, so it must not lead to another place.
    let name = name_of(&address);
    let strange = |c: char| c.is_whitespace() || c.is_control() || "\\\"<>|*".contains(c);
    if address.contains(strange) || name.is_empty() || name.starts_with(['.', '-']) || name.ends_with('.') {
        return Err(example.into());
    }
    if let Some(rest) = address.strip_prefix("https://") {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        if host.contains('@') {
            return Err("Remove the user name and password from the address. Git asks you to sign in.".into());
        }
        if host.contains('.') && !path.trim_matches('/').is_empty() {
            return Ok(address.trim_end_matches('/').to_owned());
        }
    } else if (address.starts_with("git@") && address.contains(':')) || address.starts_with("ssh://git@") {
        return Ok(address);
    }
    Err(example.into())
}

/// The last part of an address, used as the folder name of a clone.
pub fn name_of(address: &str) -> String {
    let name = address.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or("");
    name.trim_end_matches(".git").to_owned()
}

/// Whether git knows who makes the commits.
pub fn has_identity(folder: &Path) -> bool {
    ["user.name", "user.email"].iter().all(|k| run(folder, &["config", k]).is_ok_and(|v| !v.trim().is_empty()))
}

/// Stores the name and email for this project only.
pub fn set_identity(folder: &Path, name: &str, email: &str) -> Result<(), String> {
    run(folder, &["config", "user.name", name.trim()])?;
    run(folder, &["config", "user.email", email.trim()]).map(drop)
}

pub fn init(folder: &Path) -> Result<(), String> {
    run(folder, &["init", "-b", "main"]).map(drop)
}

pub fn set_remote(folder: &Path, address: &str) -> Result<(), String> {
    let verb = if run(folder, &["remote", "get-url", "origin"]).is_ok() { "set-url" } else { "add" };
    run(folder, &["remote", verb, "origin", address]).map(drop)
}

/// Commits everything in the folder.
pub fn commit(folder: &Path, message: &str) -> Result<(), String> {
    run(folder, &["add", "-A", "--", "."])?;
    let merging = run(folder, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).is_ok();
    let mut args = vec!["commit", "-m", message];
    if !merging {
        // Leaves out changes staged elsewhere when the project is part of a larger repository.
        args.extend(["--", "."]);
    }
    run(folder, &args).map(drop).map_err(|e| {
        if e.contains("nothing to commit") { "There are no changes to commit.".into() } else { e }
    })
}

pub fn push(folder: &Path) -> Result<(), String> {
    run(folder, &["push", "-u", "origin", "HEAD"]).map(drop).map_err(|e| {
        if e.contains("[rejected]") {
            "The project on the server has newer changes. Pull them first, then push again.".into()
        } else {
            e
        }
    })
}

pub fn pull(folder: &Path) -> Result<(), String> {
    run(folder, &["pull", "--no-rebase", "--no-edit", "origin", "HEAD"]).map(drop).map_err(|e| {
        if e.contains("CONFLICT") {
            "You and someone else changed the same lines. Fix the marked places, then commit.".into()
        } else if e.contains("would be overwritten") {
            "The new changes affect files that you also changed. Commit your changes first, then pull.".into()
        } else {
            e
        }
    })
}

/// Gives up a pull that ended in conflicts.
pub fn cancel_merge(folder: &Path) -> Result<(), String> {
    run(folder, &["merge", "--abort"]).map(drop)
}

/// Asks the server for news without changing any files.
pub fn fetch(folder: &Path) -> Result<(), String> {
    run(folder, &["fetch", "--quiet", "origin"]).map(drop)
}

pub fn clone(address: &str, folder: &Path) -> Result<(), String> {
    let parent = folder.parent().ok_or("Choose a folder.")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("Could not create folder: {e}"))?;
    run(parent, &["clone", "--", address, &folder.to_string_lossy()]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_status_output() {
        let text = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
            1 .M N... 100644 100644 100644 a b my file.tex\0\
            2 R. N... 100644 100644 100644 a b R100 new.tex\0old.tex\0\
            u UU N... 1 2 3 4 a b c both.tex\0? an image.png\0";
        let status = parse_status(text);
        assert_eq!((status.branch.as_str(), status.ahead, status.behind, status.published), ("main", 2, 1, true));
        let changes: Vec<_> = status.changes.iter().map(|c| (c.kind, c.path.as_str())).collect();
        assert_eq!(changes, [("Changed", "my file.tex"), ("Renamed", "new.tex"), ("Conflict", "both.tex"), ("New", "an image.png")]);
    }

    #[test]
    fn checks_addresses() {
        assert_eq!(check_address(" github.com/a/b/ ").unwrap(), "https://github.com/a/b");
        assert!(check_address("git@github.com:a/b.git").is_ok());
        for bad in ["", "https://me:secret@github.com/a/b", "--upload-pack=x", "ext::sh -c x", "https://github.com", "file:///c"] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
        for bad in [r"https://a.b/c/..\..\.ssh", "https://a.b/c/..", "https://a.b/c/.ssh", r"git@a.b:C:\x", "https://a.b/c/\u{1}x", "https://a.b/.git"] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
        assert_eq!(name_of("https://github.com/a/my-thesis.git"), "my-thesis");
        assert_eq!(without_password("https://me:secret@github.com/a/b"), "https://github.com/a/b");
        assert_eq!(without_password("git@github.com:a/b"), "git@github.com:a/b");
        assert_eq!(name_of("git@github.com:a/b"), "b");
    }

    #[test]
    fn two_people_share_a_project() {
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-git");
        let (server, ann, ben) = (base.join("server.git"), base.join("ann"), base.join("ben"));
        fs::create_dir_all(&ann).unwrap();
        fs::create_dir_all(&server).unwrap();
        if state(&ann) == State::NoGit {
            return;
        }
        assert_eq!(state(&ann), State::NoRepository);
        run(&server, &["init", "--bare", "-b", "main"]).unwrap();
        init(&ann).unwrap();
        set_identity(&ann, "Ann", "ann@example.com").unwrap();
        assert!(has_identity(&ann));
        fs::write(ann.join("main.tex"), "one\ntwo\nthree\n").unwrap();
        set_remote(&ann, &server.to_string_lossy()).unwrap();
        commit(&ann, "First").unwrap();
        assert_eq!(commit(&ann, "Again").unwrap_err(), "There are no changes to commit.");
        push(&ann).unwrap();

        clone(&server.to_string_lossy(), &ben).unwrap();
        set_identity(&ben, "Ben", "ben@example.com").unwrap();
        fs::write(ben.join("main.tex"), "ONE\ntwo\nthree\n").unwrap();
        commit(&ben, "Capitals").unwrap();
        push(&ben).unwrap();

        // Changes in different places are combined.
        fs::write(ann.join("notes.tex"), "mine\n").unwrap();
        commit(&ann, "Notes").unwrap();
        assert!(push(&ann).unwrap_err().contains("Pull them first"));
        fetch(&ann).unwrap();
        let State::Ready(status) = state(&ann) else { panic!() };
        assert_eq!((status.ahead, status.behind), (1, 1));
        pull(&ann).unwrap();
        assert!(fs::read_to_string(ann.join("main.tex")).unwrap().starts_with("ONE"));
        push(&ann).unwrap();

        // Changes to the same line are a conflict that can be cancelled.
        pull(&ben).unwrap();
        fs::write(ben.join("main.tex"), "ONE\nben\nthree\n").unwrap();
        commit(&ben, "Ben").unwrap();
        push(&ben).unwrap();
        fs::write(ann.join("main.tex"), "ONE\nann\nthree\n").unwrap();
        assert!(pull(&ann).unwrap_err().contains("Commit your changes first"));
        commit(&ann, "Ann").unwrap();
        assert!(pull(&ann).unwrap_err().contains("same lines"));
        let State::Ready(status) = state(&ann) else { panic!() };
        assert!(status.merging && status.changes[0].kind == "Conflict");
        cancel_merge(&ann).unwrap();
        assert!(fs::read_to_string(ann.join("main.tex")).unwrap().contains("ann"));
        let _ = fs::remove_dir_all(base);
    }
}
