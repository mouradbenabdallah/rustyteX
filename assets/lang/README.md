# Languages

Every language of the app is one file here. `fr.po` is French. You can change a translation right on
GitHub, or with a program such as [Poedit](https://poedit.net). You do not need to know Rust.

```
#: src/view/welcome.rs
msgid "rustyteX {version} is available"
msgstr "rustyteX {version} est disponible"
```

- `msgid` is the English text. Leave it as it is.
- `msgstr` is your translation. If it is empty, people see the English text.
- Words in braces such as `{version}` are filled in by the app. Keep them, in any order.
- `msgstr[0]` is for one and `msgstr[1]` is for several.
- If the English text has several sentences, the first one is the title of a message and the others
  say what to do. Keep that order.
- Names of commands, packages and programs stay as they are.

## A new language

1. Copy `rustytex.pot` to a file with the code of your language, for example `it.po` for Italian, and
   translate as much as you like.
2. Add one line to `ALL` in `src/lang.rs`, or ask for it when you send your file.

Languages that are written from right to left, such as Arabic, need more work in the app. Please open
an issue first.

## After changing texts in the code

`cargo test --release lang::` puts new texts into all files here, without a translation, and removes
old ones. It also checks that the braces fit.
