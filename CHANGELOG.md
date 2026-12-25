# Changelog

## 3.1.1

- Packages for Ubuntu, Debian and Arch with TeX included, and an archive for every other Linux
- The app and the Windows installer also speak French. The app uses the language of the computer; to change it, choose *View > Language*
- Your own templates: put a folder with a document into the templates folder, which opens with *New project > Add your own*
- Fonts that come with TeX are found by their names, as in `\setmainfont{TeX Gyre Termes}`
- Program code in listings and in `\verb` is shown as it is, and no longer causes wrong headings, colors or spelling mistakes
- The spell checker leaves out mail addresses and file names
- The search for symbols also knows French names and the names of the groups
- Everything fits into a small window, also with a long project name
- The PDF stays complete when Windows or another program has deleted temporary files of the app
- Writing in very long files is about three times faster
- When a LaTeX package cannot be downloaded from one server, another one is tried
- The Fedora package brings all the display libraries that the app needs

## 3.0.1

- A damaged picture no longer stops the PDF: every page is shown, with a gray box in place of the picture, and the list of problems names it
- A note when a photo is only half downloaded, or lies on its side in the PDF, with a button that turns it
- Pictures that you add are turned the right way, and WebP, GIF and BMP files are converted
- A new picture or chapter no longer makes the next compile slow
- Formula previews come back by themselves when LaTeX could not run for a moment, and one wrong formula no longer hides the others
- Clear messages when there is not enough memory, and when the project folder was moved or renamed

## 3.0.0

If you installed a test version of 3.0.0, install this one over it.

### Faster

- Much faster compiling: the chapter you are writing appears first, in under a second for most reports, while the whole document is compiled at the same time; pictures and packages are prepared only once
- A document opens with the pages from last time
- Live preview: the PDF updates shortly after you stop typing, and only changed pages fade
- The preview stays sharp while you scroll and after compiling, with smooth zoom (Ctrl+wheel or pinching) and page thumbnails
- Faster start, and a softer switch between the light and dark theme
- Documents in folders with thousands of other files, such as Downloads, open at once

### Writing

- Visual editor: headings, lists, formulas, tables and pictures look like the finished document while you edit; switch between Code and Visual above the text
- Formatting toolbar, and lists that continue when you press Enter
- Table editor that works like a small spreadsheet, also for tables already in the document
- Symbol panel with search, and a pad where you draw a symbol to find it
- Formulas are shown as they will be printed while you write them
- Paste or drop a picture to add it to the document
- Suggestions for commands, environments, labels, citations and files while you type
- Spell checking in English and French, with corrections on right-click
- Find and replace in a file or in the whole project
- Jump between code and PDF: double-click either one, or press Ctrl+J
- Document outline that follows included files
- Tabs for open files; drag to reorder them, and scroll through them with the mouse wheel when there are many
- A tab for pictures, with the other pictures of the folder, and for PDF figures
- Template gallery with preview pictures
- Command palette with Ctrl+Shift+P, focus mode and full-screen presentation
- Ctrl+B is now bold, Ctrl+Shift+E opens and closes the file list, and Ctrl+W closes the current tab

### When something goes wrong

- Mistakes are explained in simple words, and many are repaired with one click; the pages that work are shown anyway
- Missing LaTeX packages and fonts are installed with one click
- A damaged picture is named, with the line that uses it
- When a file cannot be opened or saved, the app says why and what to do: another program is using it, the disk is full, OneDrive has not downloaded it, or a virus scanner blocks it
- A file that is only a part of a document gets one clear answer, and one click makes it a document
- Text is saved safely, and kept if a file cannot be saved or the app fails
- Report a problem from the Help menu; you see and send the report yourself

### Projects

- Finds the main document whatever its name is, also in a subfolder. Opening a chapter, or a folder with chapters, opens the whole project
- Importing a ZIP says what is wrong with a damaged, locked or RAR file, leaves no half-finished folder behind, and keeps accents in names from a Mac
- Importing and exporting run in the background, and pictures are packed faster
- New projects go to the real Documents folder, also when it is in OneDrive or on another disk
- Works for Windows users with an accent in their name, and with accents and spaces in the names of folders and bibliographies
- The visual editor finds pictures in the folders of `\graphicspath`, and shows a picture again when another program changed it
- The Fedora package comes with French for LaTeX

### Working together

- Share a project with an invitation and see everyone's cursor; connections are encrypted end to end
- GitHub sync: commit, push, pull and clone from the app, using your installed Git. The app helps to install Git when it is missing

### Security

- Projects from other people cannot start programs on your computer; pictures from the internet are not loaded, and sessions and downloads are better protected

## 2.1.0

- The Windows installer and portable version now include TeX, so documents compile right after installation
- New design with clear typography, LaTeX syntax colors, line numbers and a file tree
- Welcome page to create a project, open a folder, import a ZIP or continue a recent project
- Animated light and dark theme switch, and smooth motion throughout
- Problems are listed under the editor; click one to jump to its line
- The PDF preview is one continuous scroll instead of single pages, and keeps its place when you compile
- A notification appears when a new version is available; it can be turned off under Help > About
- TeX installed while rustyteX is running is found without a restart

## 2.0.0

First public release.

- Open `.tex` files and project folders, with a live PDF preview
- Compile with XeTeX, BibTeX and Biber using your installed TeX
- Project tree, autosave, error list, templates, ZIP import and export
- Windows installer and portable version, Fedora package
