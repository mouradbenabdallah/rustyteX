# rustyteX

**TeXLocal** is a desktop LaTeX reader and editor for Windows and Fedora, written in Rust.
Open a `.tex` file, see the PDF next to the source, edit and recompile. Your files stay on
your computer.

- Open a `.tex` file or project folder: from the menu, by drag and drop, or with `texlocal paper.tex`
- PDF preview with page navigation and zoom, and PDF export
- Compiles with XeTeX, with automatic reruns and BibTeX/Biber
- Project tree, autosave, error list and full log
- Templates (report, article, homework, letter, resume) and ZIP import/export
- Light and dark themes

## Install

Download a build from the latest run on the [Actions page](https://github.com/mouradbenabdallah/rustyteX/actions)
(sign in to GitHub, open a run, scroll to *Artifacts*).

TeXLocal needs a TeX installation that provides `xelatex`. It is found automatically.

**Windows:** unzip and run `texlocal.exe`. For TeX, install [MiKTeX](https://miktex.org/download):

```
winget install MiKTeX.MiKTeX
```

To open files by double-click, right-click a `.tex` file, choose *Open with*, and pick `texlocal.exe`.

**Fedora:** unzip, then

```
sudo dnf install ./texlocal-*.rpm
```

This also installs a basic TeX Live. For more LaTeX packages: `sudo dnf install texlive-scheme-medium`.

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

## License

MIT
