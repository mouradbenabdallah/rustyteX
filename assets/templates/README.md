# Templates

Every folder here is one template under *New project*. To add one, add a folder. You do not need to
change any code.

```
assets/templates/my-university/
    main.tex          the document; more files and folders are welcome
    logo.png          pictures work too
    template.txt      its name and place in the list
    preview.png       a small picture of the first page, 280 pixels wide
```

`template.txt` has two lines:

```
name: My university
order: 200
```

- Write `@TITLE@` where the name of the project belongs, for example `\title{@TITLE@}`.
- Use only packages that come with TeX Live, and text and pictures that everybody may use.
- With Rust installed, `cargo test --release draws_missing_template_pictures -- --ignored` makes
  `preview.png` for you, and `cargo test --release every_template_compiles` tries the template.
  Without Rust, take a picture of the first page yourself. GitHub tries it for you.

You can also try a template before you send it: in rustyteX, choose *New project* and *Add your own*,
and put the folder there.
