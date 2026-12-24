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

Open a `.tex` file, see the PDF next to the source, and edit: the preview updates by itself.
There is no account, and your documents are ordinary files on your computer. They leave it only if
you share a project or sync it with GitHub.
TeX is included on Windows and installed automatically on Fedora.

## Features

- **Opens what you have:** a single `.tex` file or a whole project folder, from the menu, by drag and drop, or from the command line
- **Visual editor:** write with real headings, lists, formulas, tables and pictures, or switch to the LaTeX code at any time
- **Toolbar, table editor and symbol search;** you can also draw a symbol to find it
- **Formula preview** while you type, and pictures added by pasting them
- **Work together** on one project, with everyone's cursor visible ([how it works](#work-together))
- **GitHub sync:** commit, push and pull without leaving the app; it needs [Git](https://git-scm.com), and the app helps you install it
- **Missing LaTeX packages** are installed with one click
- **Continuous PDF preview:** scroll through the whole document, zoom, and keep your place when you recompile
- **Citations and references** resolved automatically with BibTeX or Biber and repeated XeTeX runs
- **Live preview** that updates shortly after you stop typing
- **Jump between code and PDF** by double-clicking either one
- **Suggestions while you type:** commands, environments, labels, citations and files
- **Find and replace** in one file or the whole project
- **Outline, tabs and a command palette** to move around large documents
- **Spell checking** in English and French
- **Focus mode** for writing and **full-screen presentation** for slides
- **Clear errors:** problems are listed under the editor; click one to jump to its line
- **Autosave** while you type
- **Template gallery** with previews: reports, papers, theses, slides, letters, resumes and more
- **Welcome page** to start a project, open a folder, import a ZIP or continue a recent project
- **ZIP import and export** to move projects between computers
- **Light and dark themes** with an animated switch
- **Update notifications** when a new version is released

![The visual editor shows headings, formulas and lists as they will look](docs/screenshot-visual.png)

| Suggestions while typing | Search in the project |
| --- | --- |
| ![A list of commands under the word being typed](docs/screenshot-complete.png) | ![Search results from all files](docs/screenshot-find.png) |

| Welcome page | Light theme | Errors |
| --- | --- | --- |
| ![The welcome page with recent projects](docs/screenshot-welcome.png) | ![The light theme](docs/screenshot-light.png) | ![A LaTeX error shown with its file and line](docs/screenshot-error.png) |

## Install

Get the app from the [latest release](https://github.com/mouradbenabdallah/rustyteX/releases/latest).

### Windows 10 and 11

Download and run the file ending in `windows-x64-setup.exe`. TeX is included, so there is nothing
else to install. The installer is not code-signed, so Windows may show a warning: choose
*More info*, then *Run anyway*.

To open files by double-click, right-click a `.tex` file, choose *Open with*, and pick rustyteX.
If you prefer not to install anything, unpack the `portable.zip` instead.

The included TeX has the most common LaTeX packages. If a document needs another one, rustyteX
tells you and installs it when you press *Install*.

### Fedora

Download the `.rpm` file, then:

```
sudo dnf install ./rustytex-*.x86_64.rpm
```

This also installs a basic TeX Live. If a document needs another LaTeX package, rustyteX tells you
and lets Fedora install it when you press *Install*.

## Use

```
rustytex                 # show the welcome page
rustytex paper.tex       # open and compile one document
rustytex my-thesis/      # open a project folder
rustytex --relay         # run a relay for working together
```

| Key | Action |
| --- | --- |
| Ctrl+Enter | Compile |
| Ctrl+S | Save |
| Ctrl+N | New file |
| Ctrl+O | Open folder |
| Ctrl+W | Close tab |
| Ctrl+Tab | Next tab |
| Ctrl+Shift+P | Command palette |
| Ctrl+F | Find |
| Ctrl+H | Find and replace |
| Ctrl+Shift+F | Find in project |
| Ctrl+J | Show the current line in the PDF |
| F5 | Present the PDF |
| F11 | Focus mode |
| Ctrl+E | Export PDF |
| Ctrl+Shift+E | Show or hide files |
| Ctrl+B, Ctrl+I | Bold, italic |
| Ctrl+M, Ctrl+Shift+M | Formula in the text, on its own line |
| Ctrl+L | Show or hide the log |

If you open a `.tex` file directly, that file is compiled. If you open a folder, rustyteX compiles
its `main.tex`, or the file you are editing if there is no `main.tex`.

To use a different TeX installation, set the `TEXBIN` environment variable to the folder that
contains `xelatex`.

At startup, rustyteX asks GitHub for the latest version number and nothing else. To turn this
off, open *Help > About rustyteX* and untick *Check for updates at startup*.

## Work together

Open *File > Work together*, choose *Start sharing*, and send the invitation to the others. They paste
it under *Join a shared project* on the welcome page. Everyone gets a full copy of the project.

- **In the same network** this works directly. Windows may ask once whether rustyteX may use the network.
- **Over the internet** you need a relay, because home networks block incoming connections. Run
  `rustytex --relay` on any server that can be reached on TCP port 47600, and enter its address when
  you start sharing.

Everything is encrypted between the participants with a key that is part of the invitation; a relay
only passes it on and stores nothing. Anyone who has the invitation can read and change the project
while it is shared, so send it only to people you trust. The session ends when the person who started
it closes the project. Deleting or renaming a file is not passed on to the others.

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
The Windows packages also contain [TinyTeX](https://yihui.org/tinytex/), a TeX Live distribution whose
programs and packages have their own free licenses; see `resources/TinyTeX`. Their source code is
available from [TeX Live](https://tug.org/texlive/) and [CTAN](https://ctan.org).
Built with [egui](https://github.com/emilk/egui) and [hayro](https://github.com/LaurenzV/hayro), and the fonts
[Inter](https://rsms.me/inter/), [JetBrains Mono](https://www.jetbrains.com/lp/mono/), [STIX](https://www.stixfonts.org) and [Phosphor](https://phosphoricons.com).
