// Checks GitHub for a newer release. Nothing is downloaded or installed automatically.

use std::path::PathBuf;

use crate::compile::quiet_command;

pub const RELEASES_URL: &str = "https://github.com/mouradbenabdallah/rustyteX/releases/latest";

/// Returns the version of the latest release if it is newer than this app. Blocks for up to
/// 15 seconds, so call it from a background thread. Any failure, such as being offline, is None.
pub fn newer_version() -> Option<String> {
    // curl ships with Windows 10 and later and with Fedora.
    let curl = match std::env::var_os("SystemRoot") {
        Some(root) if cfg!(windows) => PathBuf::from(root).join("System32").join("curl.exe"),
        _ => PathBuf::from("curl"),
    };
    // The "latest" page redirects to .../releases/tag/v1.2.3; only that address is needed.
    let output = quiet_command(&curl)
        .args(["--silent", "--head", "--proto", "=https", "--max-time", "15"])
        .args(["--write-out", "\n%{redirect_url}", RELEASES_URL])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let latest = tag_version(text.lines().last()?)?;
    is_newer(&latest, env!("CARGO_PKG_VERSION")).then_some(latest)
}

fn tag_version(url: &str) -> Option<String> {
    let version = url.trim().rsplit_once("/releases/tag/v")?.1;
    parse(version).map(|_| version.to_string())
}

fn parse(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse(candidate), parse(current)), (Some(a), Some(b)) if a > b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_as_numbers() {
        assert!(is_newer("2.10.0", "2.9.3"));
        assert!(!is_newer("2.0.0", "2.0.0"));
        assert!(!is_newer("1.9.9", "2.0.0"));
        assert!(!is_newer("nonsense", "2.0.0"));
    }

    #[test]
    fn reads_version_from_release_address() {
        let url = "https://github.com/mouradbenabdallah/rustyteX/releases/tag/v2.1.0";
        assert_eq!(tag_version(url).as_deref(), Some("2.1.0"));
        assert_eq!(tag_version("https://github.com/mouradbenabdallah/rustyteX/releases"), None);
        assert_eq!(tag_version(""), None);
    }
}
