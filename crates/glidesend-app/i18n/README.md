# The app's words

Every word the app shows comes from the files in this folder: one file per language, named by its
tag (`en.json`, `ar.json`, `de.json`, …). The code never holds a sentence; it asks for a text by
its name, such as `tr(lang, "chat_view.disconnect_from_alias")`.

- **`en.json` is the base.** It has every name the app uses. A language that lacks a name shows
  the English words for it, so a missing translation never breaks anything.
- **Every language is complete** (since 1.0.1). A new text is written in English and Arabic first;
  the other languages get it before the release that shows it.
- **Arabic is standard Arabic**, in the plain words people know from other apps (حذف, إعادة توجيه,
  رمز PIN), not a dialect. Buttons are nouns (إرسال), and instructions speak to the reader (اضغط).
- **Names** read as `<where>.<what>`: the screen or part of the app first (`bubble_view`,
  `notice`, `actions`, `date`), then a few words of the English text. `common.` holds the words
  used in several places (`common.cancel`, `common.n_files`). A name never changes when its
  words do, so fixing a sentence in English leaves every translation of it in place.

## Fields

`{alias}`, `{size}`, `{count}` and the like are filled in by the app. Keep each one a translation
uses written exactly as in English; leave one out only where the language has no need of it.

## Counts

A text that depends on a number is an object with one form per plural category, as in Unicode
CLDR: `zero`, `one`, `two`, `few`, `many` and `other`. Only `other` is required; a missing form
falls back to it.

```json
"common.n_files": {
  "one": "ملف واحد",
  "two": "ملفان",
  "few": "{count} ملفات",
  "many": "{count} ملفًا",
  "other": "{count} ملف"
}
```

Arabic uses `few` for 3 to 10 and `many` for 11 to 99; English uses only `one` and `other`. The
rules for each language are in `plural_category` in `src/locale.rs`.

## Checking a change

```bash
cargo test -p glidesend-app locale
```

The tests fail when a name the code asks for is missing from `en.json` or `ar.json`, when a name
in a file is one the code no longer uses, when a translation names a field English does not
have, or when a form is not a CLDR category.

## The browser pages

The pages a browser opens (Web Share and receiving from a browser) take their words from
`crates/glidesend-core/src/browser_i18n.json`: one section per language, with the same rules,
names starting with `browser.`.
