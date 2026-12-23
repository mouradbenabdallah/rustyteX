<div align="center">

<img src="packaging/rustytex.svg" width="96" alt="">

# rustyteX

**An offline LaTeX reader and editor for Windows and Fedora, written in Rust.**

[![Build](https://github.com/mouradbenabdallah/rustyteX/actions/workflows/build.yml/badge.svg)](https://github.com/mouradbenabdallah/rustyteX/actions/workflows/build.yml)
[![Latest release](https://img.shields.io/github/v/release/mouradbenabdallah/rustyteX)](https://github.com/mouradbenabdallah/rustyteX/releases/latest)
[![MIT license](https://img.shields.io/github/license/mouradbenabdallah/rustyteX)](LICENSE)

[Download](https://github.com/mouradbenabdallah/rustyteX/releases/latest) · [Install](#install) · [Build from source](#build-from-source)

![rustyteX with LaTeX source on the left and the PDF on the right](docs/screenshot-main.png)

</div>

Open a `.tex` file, see the PDF next to the source, edit, and press Ctrl+Enter to rebuild.
There is no account and no upload: your documents are ordinary files on your computer.

## Features

- **Opens what you have:** a single `.tex` file or a whole project folder, from the menu, by drag and drop, or from the command line
- **PDF preview** with page navigation, zoom and export
- **Citations and references** resolved automatically with BibTeX or Biber and repeated XeTeX runs
- **Clear errors:** the file and line are shown above the editor, with the full log one click away
- **Autosave** while you type
- **Templates** for reports, articles, homework, letters and resumes
- **ZIP import and export** to move projects between computers
- **Light and dark themes**

| Light theme | Errors |
| --- | --- |
| ![The light theme](docs/screenshot-light.png) | ![A LaTeX error shown with its file and line](docs/screenshot-error.png) |

## Install

rustyteX comes in two parts: the app, and a TeX installation that does the typesetting.
Get the app from the [latest release](https://github.com/mouradbenabdallah/rustyteX/releases/latest).

### Windows 10 and 11

1. Download and run the file ending in `windows-x64-setup.exe`. It is not code-signed, so
   Windows may show a warning: choose *More info*, then *Run anyway*.
2. Install TeX, for example [MiKTeX](https://miktex.org/download):

   ```
   winget install MiKTeX.MiKTeX
   ```

To open files by double-click, right-click a `.tex` file, choose *Open with*, and pick rustyteX.
If you prefer not to install anything, use the `portable.zip` instead.

### Fedora

Download the `.rpm` file, then:

```
sudo dnf install ./rustytex-*.x86_64.rpm
```

This also installs a basic TeX Live. If a document needs more LaTeX packages:

```
sudo dnf install texlive-scheme-medium
```

## Use

```
rustytex                 # reopen the last project
rustytex paper.tex       # open and compile one document
rustytex my-thesis/      # open a project folder
```

| Key | Action |
| --- | --- |
| Ctrl+Enter | Compile |
| Ctrl+S | Save |
| Ctrl+O | Open project folder |

If you open a `.tex` file directly, that file is compiled. If you open a folder, rustyteX compiles
its `main.tex`, or the file you are editing if there is no `main.tex`.

**"No TeX engine" in the status bar?** Install TeX as shown above and restart rustyteX. If `xelatex`
is in an unusual place, set the `TEXBIN` environment variable to its folder.

## Build from source

With [Rust](https://rustup.rs) installed (on Fedora also `gcc`):

```
git clone https://github.com/mouradbenabdallah/rustyteX
cd rustyteX
cargo run --release
```

`cargo test` runs the tests. Those that need `xelatex` are skipped if it is not installed.

## Contributing

Issues and pull requests are welcome. Please run `cargo test` before opening a pull request.

To publish a release, update the version in `Cargo.toml` and `CHANGELOG.md`, then push a
matching tag such as `v2.0.0`. GitHub Actions builds and uploads the packages.

## License

[MIT](LICENSE). Release packages include the licenses of the bundled libraries.
Built with [egui](https://github.com/emilk/egui) and [hayro](https://github.com/LaurenzV/hayro).
