# rustyteX

A desktop LaTeX reader and editor for Windows and Fedora, written in Rust.
Open a `.tex` file, see the PDF next to the source, edit and recompile. Your files stay on
your computer.

- Open a `.tex` file or project folder: from the menu, by drag and drop, or with `rustytex paper.tex`
- PDF preview with page navigation and zoom, and PDF export
- Compiles with XeTeX, with automatic reruns and BibTeX/Biber
- Project tree, autosave, error list and full log
- Templates (report, article, homework, letter, resume) and ZIP import/export
- Light and dark themes

## Install

Download from the [latest release](https://github.com/mouradbenabdallah/rustyteX/releases/latest).

### Windows 10 and 11

1. Run `rustyteX-…-windows-x64-setup.exe`. The installer is not code-signed, so Windows may
   show a warning: choose *More info*, then *Run anyway*.
2. Install TeX, for example [MiKTeX](https://miktex.org/download): `winget install MiKTeX.MiKTeX`

To open files by double-click, right-click a `.tex` file, choose *Open with*, and pick rustyteX.
There is also a portable ZIP that needs no installation.

### Fedora

```
sudo dnf install ./rustytex-*.x86_64.rpm
```

This also installs a basic TeX Live. For more LaTeX packages: `sudo dnf install texlive-scheme-medium`.

### TeX

rustyteX uses your TeX installation and finds `xelatex` automatically.
If `xelatex` is somewhere unusual, set the `TEXBIN` environment variable to its folder.

## Shortcuts

| Key | Action |
| --- | --- |
| Ctrl+Enter | Compile |
| Ctrl+S | Save |
| Ctrl+O | Open project folder |

## Which file is compiled

The `.tex` file you opened directly. If you opened a folder: its `main.tex`, otherwise the
file you are editing.

## Build from source

With [Rust](https://rustup.rs) installed (on Fedora also `gcc`):

```
cargo run --release
cargo test
```

Tests that need `xelatex` are skipped if it is not installed.

## Contributing

Issues and pull requests are welcome. Please run `cargo test` before opening a pull request.

To publish a release, update the version in `Cargo.toml` and `CHANGELOG.md`, then push a
matching tag such as `v2.0.0`. GitHub Actions builds and uploads the packages.

## License

[MIT](LICENSE). Release packages include the licenses of the bundled libraries.
