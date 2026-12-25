// Embeds the icon and version information in the Windows executable.
fn main() {
    println!("cargo:rerun-if-changed=packaging/rustytex.ico");
    #[cfg(windows)]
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
