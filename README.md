<div align="center">

<a href="#download"><img src="docs/banner.svg" width="100%" alt="rustyteX: write LaTeX on the left and see the PDF on the right. For Windows, Linux and macOS."></a>

**The fast LaTeX editor for Windows, Linux and macOS.**<br>
Write on the left and see the PDF on the right. It works offline, without an account, and it is free.

[![Version](https://img.shields.io/github/v/release/mouradbenabdallah/rustyteX?label=version&color=c8501e)](https://github.com/mouradbenabdallah/rustyteX/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/mouradbenabdallah/rustyteX/total?color=2370cd)](https://github.com/mouradbenabdallah/rustyteX/releases)
[![Build](https://github.com/mouradbenabdallah/rustyteX/actions/workflows/build.yml/badge.svg)](https://github.com/mouradbenabdallah/rustyteX/actions/workflows/build.yml)
[![License](https://img.shields.io/github/license/mouradbenabdallah/rustyteX?color=0a7d3b)](LICENSE)
[![Stars](https://img.shields.io/github/stars/mouradbenabdallah/rustyteX?style=flat&color=8957e5)](https://github.com/mouradbenabdallah/rustyteX/stargazers)

[**Download**](#download) &nbsp;&middot;&nbsp; [**Features**](#features) &nbsp;&middot;&nbsp; [**Install**](#install) &nbsp;&middot;&nbsp; [**Contribute**](#contributing) &nbsp;&middot;&nbsp; [**Contact**](#contact)

</div>

<p align="center"><img src="docs/line.svg" width="100%" height="4" alt=""></p>

## Download

One click, no account. Pick your system:

| Your computer | Get rustyteX | LaTeX engine |
| :--- | :---: | :--- |
| **Windows** 10 and 11 | [![Download for Windows](https://img.shields.io/badge/Download-Windows-0078d4?style=for-the-badge)](https://github.com/mouradbenabdallah/rustyteX/releases/download/v3.2.0/rustyteX-3.2.0-windows-x64-setup.exe) | Included |
| **Ubuntu**, Debian, Linux Mint | [![Download for Ubuntu](https://img.shields.io/badge/Download-Ubuntu-e95420?style=for-the-badge&logo=ubuntu&logoColor=white)](https://github.com/mouradbenabdallah/rustyteX/releases/download/v3.2.0/rustytex_3.2.0_amd64.deb) | Included |
| **Arch** | [![Download for Arch](https://img.shields.io/badge/Download-Arch-1793d1?style=for-the-badge&logo=archlinux&logoColor=white)](https://github.com/mouradbenabdallah/rustyteX/releases/download/v3.2.0/rustytex-bin-3.2.0-1-x86_64.pkg.tar.zst) | Included |
| **Fedora** | [![Download for Fedora](https://img.shields.io/badge/Download-Fedora-51a2da?style=for-the-badge&logo=fedora&logoColor=white)](https://github.com/mouradbenabdallah/rustyteX/releases/download/v3.2.0/rustytex-3.2.0-1.x86_64.rpm) | Installed with it |
| **macOS** (experimental), Apple Silicon | [![Download for macOS](https://img.shields.io/badge/Download-macOS-000000?style=for-the-badge&logo=apple&logoColor=white)](https://github.com/mouradbenabdallah/rustyteX/releases/download/v3.2.0/rustyteX-3.2.0-macos.dmg) | Included |

Other Linux, or nothing to install? Take a portable file from the
[latest release](https://github.com/mouradbenabdallah/rustyteX/releases/latest). Stuck? See [Install](#install).

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/main-dark.png">
  <img src="docs/main-light.png" alt="rustyteX with the project on the left, LaTeX source in the middle and the PDF on the right">
</picture>

</div>

<p align="center"><img src="docs/line.svg" width="100%" height="4" alt=""></p>

## Fast, also with 200 pages

Change a word, and the chapter you are writing is there after less than a second. The other pages
follow a moment later.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/speed-dark.svg">
  <img src="docs/speed-light.svg" width="760" alt="Bar chart: seconds to compile after a change, for reports of 50, 100 and 200 pages. The numbers are in the table below.">
</picture>

| Report | Your chapter | All pages | XeLaTeX on its own |
| :--- | ---: | ---: | ---: |
| **50 pages**, 40 pictures | **0.6 s** | 1.2 s | 6.7 s |
| **100 pages**, 83 pictures | **0.7 s** | 2.0 s | 13.2 s |
| **200 pages**, 171 pictures | **0.7 s** | 3.7 s | 26.4 s |

- **Packages are loaded once** and not again for every PDF.
- **Pictures are prepared once**, and again only when they change.
- **Your chapter is compiled on its own** while the whole document is compiled at the same time.
- **Writing stays quick in long files:** only the lines you see are colored and spell checked.

<details>
<summary><b>How this was measured</b></summary>
<br>

On an ordinary PC (Intel Core i5-12400F, Windows 11), with reports that have chapters of about
11 pages, pictures, tables, formulas, a table of contents and sources. The times are the middle of
eight changes in different chapters. *XeLaTeX on its own* is one run of `xelatex` with the same
report; a finished document often needs two or three of them.

The very first time, everything has to be prepared: the first pages of these reports appear after
2 to 6 seconds, and all pages after 4 to 12 seconds. When you open a report again, the pages from
last time are there at once.

To measure your own computer, [get the source code](#build-from-source) and run
`cargo test --release times_reports -- --ignored --nocapture`.

</details>

<p align="center"><img src="docs/line.svg" width="100%" height="4" alt=""></p>

## Features

<table>
<tr>
<td width="50%" valign="top">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/visual-dark.png">
  <img src="docs/visual-light.png" alt="A formula, a heading and a chart in the visual editor">
</picture>
<br><b>Write without seeing code</b><br>
Headings, formulas, tables and pictures look like the finished document. Switch between Code and
Visual at any time.
</td>
<td width="50%" valign="top">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/mistakes-dark.png">
  <img src="docs/mistakes-light.png" alt="Two mistakes under the editor, each with a button that repairs it">
</picture>
<br><b>Mistakes in simple words</b><br>
See what is wrong and where, and repair many mistakes with one click. The pages that work are shown
anyway.
</td>
</tr>
<tr>
<td valign="top">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/suggest-dark.png">
  <img src="docs/suggest-light.png" alt="The labels of the project under the word being typed">
</picture>
<br><b>Suggestions while you type</b><br>
Commands, labels, citations and files of your whole project.
</td>
<td valign="top">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/table-dark.png">
  <img src="docs/table-light.png" alt="The table editor with four rows of numbers">
</picture>
<br><b>Tables like in a spreadsheet</b><br>
Fill in the cells, or paste them from Excel.
</td>
</tr>
<tr>
<td valign="top">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/symbols-dark.png">
  <img src="docs/symbols-light.png" alt="A sum sign drawn by hand, with the best matches next to it">
</picture>
<br><b>Draw a symbol to find it</b><br>
Or search it by its name.
</td>
<td valign="top">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/pictures-dark.png">
  <img src="docs/pictures-light.png" alt="A picture of the project in its own tab, with the others below">
</picture>
<br><b>Pictures</b><br>
Look at the pictures of your project and add them with one click, or paste them into the text.
</td>
</tr>
<tr>
<td valign="top">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/templates-dark.png">
  <img src="docs/templates-light.png" alt="The templates with small pictures of their first pages">
</picture>
<br><b>16 templates, and your own</b><br>
Report, PFE, thesis, slides, lab report, homework, CV, letter and more. To add your own, choose
<i>New project &gt; Add your own</i> and put a folder with your document there.
</td>
<td valign="top">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/together-dark.png">
  <img src="docs/together-light.png" alt="The cursors of two other people in the text, with their names">
</picture>
<br><b>Work together</b><br>
Invite others and see where they write. <a href="#work-together">How it works</a>
</td>
</tr>
</table>

You can also write [Typst](https://typst.app) documents (`.typ`). Typst is not included, so install it first.

**And also**

- **Opens what you have:** one `.tex` file, a folder, or a ZIP from another editor. It finds the main
  document itself, whatever its name is
- **PDF preview** in one long scroll that keeps your place. Double-click the text to find it in the PDF, and
  the other way round
- **Live preview:** the PDF follows shortly after you stop typing
- **Missing LaTeX packages** are installed with one click
- **Citations and references** with BibTeX or Biber, resolved automatically
- **Copy text from the PDF:** select it with the mouse, also across pages
- **Git sync** with GitHub, GitLab, Overleaf or any Git server: clone, commit, push and pull without leaving the app
- **One-click updates** on Windows and on installed Linux packages
- **Find and replace** in a file or in the whole project
- **Spell checking** in English and French
- **In English and French:** the app and the Windows installer speak the language of the computer.
  Change it under *View > Language*
- **Fonts of TeX by name**, as in `\setmainfont{TeX Gyre Termes}`
- **Outline, tabs and a command palette** for long documents
- **Autosave** while you type, and safe saving that never leaves half a file
- **Focus mode**, and full-screen presentation for slides
- **Light and dark theme** with an animated switch

<p align="center"><img src="docs/line.svg" width="100%" height="4" alt=""></p>

## PFE report template

Start your end of studies report with the cover, jury table and chapters already in place. Choose
*New project*, then **PFE report (French)** or **PFE report (English)**.

<p align="center">
  <img src="assets/templates/pfe-fr/preview.png" width="280" alt="Cover page of the French PFE report">
  &nbsp;&nbsp;
  <img src="assets/templates/pfe-en/preview.png" width="280" alt="Cover page of the English PFE report">
</p>

- Dedication, acknowledgments, table of contents, lists of figures and tables, and abbreviations
- General introduction, two example chapters, general conclusion, bibliography and appendices
- A back cover with the summary in French and in English
- Write your title, name and institute at the top of `main.tex`
- Put your school's logo in `images/logo.png`, and an Arabic summary in `images/arabic.jpg` if you need one

The layout is adapted from the report template by Sarah Ouerghemmi, after Nizar Tenzekhti.

**Before you hand it in**

- **Page goal:** click the word count to set how many pages you need, and see the words in each file
- **Check before submitting:** missing references, figures never mentioned and places still to fill in
- **Version history:** go back to how a file was earlier
- **Slides from the report:** a first draft of your presentation, made from your chapters

## Install

Everything is on the page of the [latest release](https://github.com/mouradbenabdallah/rustyteX/releases/latest).

### Windows 10 and 11

Download the file that ends in `windows-x64-setup.exe` and run it. TeX is included, so there is
nothing else to install.

> [!NOTE]
> The installer is not code-signed, so Windows may show a warning. Choose *More info*, then
> *Run anyway*.

> [!TIP]
> If you do not want to install anything, unpack the `portable.zip` and start `rustytex.exe`.

To open files with a double-click, right-click a `.tex` file, choose *Open with*, and pick rustyteX.

### Ubuntu, Debian and Linux Mint

Download the `.deb` file, then:

```
sudo apt install ./rustytex_*_amd64.deb
```

TeX is included. If a document needs another LaTeX package, rustyteX tells you and adds it when you
press *Install*. This works on Ubuntu 22.04, Debian 12, Linux Mint 21 and everything newer.

### Arch

Download the `.pkg.tar.zst` file, then:

```
sudo pacman -U rustytex-bin-*.pkg.tar.zst
```

TeX is included here too.

### Fedora

Download the `.rpm` file, then:

```
sudo dnf install ./rustytex-*.x86_64.rpm
```

This also installs a basic TeX Live. If a document needs another LaTeX package, rustyteX tells you
and lets Fedora install it when you press *Install*.

> [!TIP]
> On any other Linux, unpack the `linux-x64-portable.tar.xz` and start `rustytex`.

### macOS (experimental)

macOS support is new and nobody has tried it on a Mac yet. If something does not work,
[tell us](https://github.com/mouradbenabdallah/rustyteX/issues/new/choose).

1. You need a Mac with **Apple Silicon** (M1 or newer) and macOS 11 or newer.
2. Download the `.dmg` file, open it, and drag rustyteX into your *Applications* folder. TeX is
   included, so there is nothing else to install.
3. The app is not signed by Apple, so macOS blocks it the first time. Open it once, then choose
   *Open Anyway* under *System Settings > Privacy & Security*.

Two things work differently on a Mac: a font of TeX is chosen by its file name, such as
`\setmainfont{texgyretermes-regular.otf}`, and bibliographies with Biber need a very new macOS
(BibTeX works on every one).

If macOS says that the app is damaged, run this once in the Terminal:

```
xattr -dr com.apple.quarantine /Applications/rustyteX.app
```

## Use

Open a file or a folder, and write. If you open a chapter, rustyteX opens the whole project it
belongs to.

<details>
<summary><b>Keyboard shortcuts</b></summary>
<br>

On a Mac, use ⌘ where the table says Ctrl.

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

</details>

<details>
<summary><b>From the command line</b></summary>
<br>

```
rustytex                 # show the welcome page
rustytex paper.tex       # open and compile one document
rustytex my-thesis/      # open a project folder
rustytex --relay         # run a relay for working together
```

To use a different TeX installation, set the `TEXBIN` environment variable to the folder that
contains `xelatex`.

</details>

<details>
<summary><b>Your data</b></summary>
<br>

Your documents are ordinary files on your computer. They leave it only if you share a project or
sync it with a Git server.

At startup, rustyteX asks GitHub for the latest version number and nothing else. To turn this off,
open *Help > About rustyteX* and untick *Check for updates at startup*.

</details>

<p align="center"><img src="docs/line.svg" width="100%" height="4" alt=""></p>

## Work together

Open *File > Work together*, choose *Start sharing*, and send the invitation to the others. They paste
it under *Join a shared project* on the welcome page. Everyone gets a full copy of the project.

- **In the same network** this works directly. Windows may ask once whether rustyteX may use the network.
- **Over the internet** you need a relay, because home networks block incoming connections. Run
  `rustytex --relay` on any server that can be reached on TCP port 47600, and enter its address when
  you start sharing.

> [!IMPORTANT]
> Anyone who has the invitation can read and change the project while it is shared, so send it only to
> people you trust.

Everything is encrypted between the participants with a key that is part of the invitation; a relay
only passes it on and stores nothing. The session ends when the person who started it closes the
project. Deleting or renaming a file is not passed on to the others.

## Privacy

There is no account, no advertising and no tracking, and your documents stay on your computer. The app
uses the internet only for this:

- When it starts, it asks GitHub for the number of the newest version. To switch that off, clear
  *Check for updates at startup* under *Help > About rustyteX*. Updates are only downloaded and
  installed when you click *Update*.
- When you click on it: installing a LaTeX package, syncing with a Git server, sharing a project, and pages
  that open in your browser. A report of a problem is only sent if you send it there yourself.
- When compiling a Typst document that imports third-party packages (such as `@preview/...`),
  Typst downloads those packages from the Typst package registry (`packages.typst.org`) and caches
  them locally.

## Build from source

With [Rust](https://rustup.rs) installed (on Linux also `gcc`):

```
git clone https://github.com/mouradbenabdallah/rustyteX
cd rustyteX
cargo run --release
```

More about it is in [CONTRIBUTING.md](CONTRIBUTING.md).

## Contact

A question, an idea, or something does not work?

[![Discord: bllobbby](https://img.shields.io/badge/Discord-bllobbby-5865f2?style=for-the-badge&logo=discord&logoColor=white)](https://discord.com/channels/@me)
[![Open an issue](https://img.shields.io/badge/GitHub-Open_an_issue-c8501e?style=for-the-badge&logo=github&logoColor=white)](https://github.com/mouradbenabdallah/rustyteX/issues/new/choose)

On Discord, add **`bllobbby`** as a friend and write to me. In the app, *Help > Report a problem*
prepares a report that you can read and change before you send it.

<p align="center"><img src="docs/line.svg" width="100%" height="4" alt=""></p>

## Contributing

Everybody is welcome. You can [translate the app](assets/lang/README.md) or
[add a template](assets/templates/README.md) without writing code.
[CONTRIBUTING.md](CONTRIBUTING.md) explains how to build and test the app and which file does what.
Please report security problems [privately](SECURITY.md).

<p align="center"><img src="docs/line.svg" width="100%" height="4" alt=""></p>

## Thank you

<div align="center">

These people made rustyteX better with their code.

<table>
<tr>
<td align="center" valign="top" width="25%">
<a href="https://github.com/Ahmed-lasmar"><img src="https://github.com/Ahmed-lasmar.png?size=320" width="160" height="160" alt="Profile picture of Ahmed-lasmar"></a>
<br><br>
<a href="https://github.com/Ahmed-lasmar"><b>@Ahmed-lasmar</b></a>
<br>
GitLab, one-click updates,<br>the welcome screen and<br>faster writing
</td>
<td align="center" valign="top" width="25%">
<a href="https://github.com/noalibi99"><img src="https://github.com/noalibi99.png?size=320" width="160" height="160" alt="Profile picture of noalibi99"></a>
<br><br>
<a href="https://github.com/noalibi99"><b>@noalibi99</b></a>
<br>
macOS, Typst and<br>text selection in the PDF
</td>
<td align="center" valign="top" width="25%">
<a href="https://github.com/Achraf-Rejouan"><img src="https://github.com/Achraf-Rejouan.png?size=320" width="160" height="160" alt="Profile picture of Achraf-Rejouan"></a>
<br><br>
<a href="https://github.com/Achraf-Rejouan"><b>@Achraf-Rejouan</b></a>
<br>
Safer shared projects<br>and a fix in the tests
</td>
<td align="center" valign="top" width="25%">
<a href="https://github.com/rayen2005abid"><img src="https://github.com/rayen2005abid.png?size=320" width="160" height="160" alt="Profile picture of rayen2005abid"></a>
<br><br>
<a href="https://github.com/rayen2005abid"><b>@rayen2005abid</b></a>
<br>
Links in Typst files
</td>
</tr>
</table>

<a href="CONTRIBUTING.md"><b>You can be next</b></a>

</div>

## License

[MIT](LICENSE). Release packages include the licenses of the bundled libraries.
The Windows packages also contain [TinyTeX](https://yihui.org/tinytex/), a TeX Live distribution whose
programs and packages have their own free licenses; see `resources/TinyTeX`. Their source code is
available from [TeX Live](https://tug.org/texlive/) and [CTAN](https://ctan.org).
Built with [egui](https://github.com/emilk/egui) and [hayro](https://github.com/LaurenzV/hayro), and the fonts
[Inter](https://rsms.me/inter/), [JetBrains Mono](https://www.jetbrains.com/lp/mono/), [STIX](https://www.stixfonts.org) and [Phosphor](https://phosphoricons.com).
