// Embeds the icon and version information in the Windows executable.
fn main() {
    println!("cargo:rerun-if-changed=packaging/rustytex.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("packaging/rustytex.ico")
        .set("ProductName", "rustyteX")
        .compile()
        .expect("could not embed Windows resources");
}
