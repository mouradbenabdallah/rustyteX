# Contributing

Please follow the [code of conduct](CODE_OF_CONDUCT.md).

Thank you for helping. Everybody is welcome, also with a first pull request.

| I want to… | |
| --- | --- |
| say that something does not work | [Open an issue](https://github.com/mouradbenabdallah/rustyteX/issues/new/choose) |
| translate the app or correct a text | [assets/lang](assets/lang/README.md), no Rust needed |
| add a template, such as the one of my university | [assets/templates](assets/templates/README.md), no Rust needed |
| change how the app works | Read on |

For something bigger, please open an issue first, so that nobody works for nothing.

## Build and test

You need [Rust](https://rustup.rs) and on Linux also `gcc`.

```
cargo run --release              start the app
cargo test --release             run the tests, in a few minutes
cargo test --release pictures    only those with "pictures" in their name
cargo fmt                        format the code
cargo clippy --all-targets       find common mistakes
```

Tests that need LaTeX are skipped if it is not installed. To use the TeX of an installed rustyteX,
set `TEXBIN` to its folder with `xelatex`, on Windows for example
`%LOCALAPPDATA%\Programs\rustyteX\resources\TinyTeX\bin\windows`.

The tests also use the window like a person does, without showing it: see `src/view/tests`.

GitHub does all of this on Windows and Linux for every pull request. In your fork, a push to a branch
such as `try/my-idea` does the same.

## What is where

| | |
| --- | --- |
| **Window** | |
| `src/app.rs`, `src/app/` | The state of the app, what menus and keys do, opening and saving, the PDF pages |
| `src/view.rs`, `src/view/` | The main window: menus, files, problems, the first page |
| `src/editor.rs`, `src/visual.rs` | The source editor and the visual editor |
| `src/preview.rs` | The PDF preview |
| `src/tools.rs`, `src/format.rs` | The toolbar, and the changes it makes to the source |
| `src/commands.rs`, `src/search.rs` | The command palette, finding and replacing |
| `src/theme.rs` | Colors, fonts and small shared parts |
| **LaTeX** | |
| `src/compile.rs`, `src/compile/` | Runs XeTeX, BibTeX and Biber, and writes the PDF |
| `src/preamble.rs`, `src/chapters.rs`, `src/pictures.rs`, `src/kept.rs` | Make compiling fast |
| `src/help.rs` | Explains errors in simple words and repairs them |
| `src/latex.rs`, `src/table.rs`, `src/math.rs`, `src/synctex.rs` | Understand the source: outline, tables, formulas, places in the PDF |
| `src/packages.rs` | Installs missing packages |
| **Files and people** | |
| `src/project.rs`, `src/store.rs`, `src/archive.rs` | Projects, safe saving, ZIP files |
| `src/collab.rs`, `src/share.rs` | Working together |
| `src/git.rs`, `src/sync.rs` | GitHub |
| `src/lang.rs`, `src/templates.rs` | Languages and templates, which are in `assets` |

Every file begins with a comment that says what it is for.

## What matters here

- **Nobody loses text.** Write files with `store::write`, which never leaves half a file behind.
- **No error without help.** A message says what happened and what to do, in simple words:
  `store::reason` explains errors of the system.
- **Fast.** Nothing that takes time runs in the window. Use a thread and send the result back.
- **Texts can be translated.** Write `t!("Open folder")`, or `t!("Inserted {name}", name = file)`.
  Then `cargo test --release lang::` puts the new text into the language files.
- **It works offline** and is safe with documents of other people.
- If you repair a mistake, add a test that fails without your change.

## Your own version

The license allows it, also for money. If you publish one:

- Change `repository` in `Cargo.toml`. The app looks there for updates and sends its reports there.
- Please choose another name and logo, so that nobody mixes up the two. The name is in `Cargo.toml`,
  `build.rs`, `packaging` and in texts in `src` and `assets/lang`, the logo in `packaging`.
- Change `AppId` in `packaging/windows.iss`, or your installer replaces rustyteX.

## Publish a version

For maintainers. Update the version in `Cargo.toml` and add its section to `CHANGELOG.md`, then push
a matching tag such as `v3.0.0`. GitHub builds the packages, installs them on fresh computers, runs
the tests there, and publishes them if everything works. `v3.0.0-test1` makes a test version that
nobody gets as an update.
