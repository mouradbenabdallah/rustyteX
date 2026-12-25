use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    templates();
    #[cfg(windows)]
    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        icon_and_version();
    }
}

/// Makes the list of the templates in assets/templates, so that a new folder is all it takes to add
/// one. See src/templates.rs.
fn templates() {
    println!("cargo:rerun-if-changed=assets/templates");
    let root = Path::new("assets/templates");
    let mut list = String::from("&[\n");
    for folder in sorted(root).into_iter().filter(|path| path.is_dir()) {
        let mut files = Vec::new();
        collect(&folder, &folder, &mut files);
        list += &format!("({:?}, &[\n", folder.file_name().unwrap().to_string_lossy());
        for (name, path) in files {
            // Not the whole path, because somebody may move the project to another folder.
            let path = format!("/{}", path.display()).replace('\\', "/");
            list += &format!("({name:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {path:?})).as_slice()),\n");
        }
        list += "]),\n";
    }
    list += "]\n";
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("templates.rs"), list).unwrap();
}

fn collect(top: &Path, folder: &Path, files: &mut Vec<(String, PathBuf)>) {
    for path in sorted(folder) {
        if path.is_dir() {
            collect(top, &path, files);
        } else {
            files.push((path.strip_prefix(top).unwrap().to_string_lossy().replace('\\', "/"), path));
        }
    }
}

fn sorted(folder: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    paths
}

/// Embeds the icon and version information in the Windows executable.
#[cfg(windows)]
fn icon_and_version() {
    println!("cargo:rerun-if-changed=packaging/rustytex.ico");
    winresource::WindowsResource::new()
        .set_icon("packaging/rustytex.ico")
        .set("ProductName", "rustyteX")
        // What Windows shows in the task manager and under "Open with".
        .set("FileDescription", "rustyteX")
        .set("CompanyName", "rustyteX")
        .set("LegalCopyright", "Copyright (c) 2026 rustyteX")
        .compile()
        .expect("could not embed Windows resources");
}
