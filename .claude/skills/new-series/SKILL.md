---
name: new-series
description: Set up a new series in Koharu before its first chapters are translated, through Koharu's MCP server. It reads the chapters' Japanese, an older English translation if there is one and facts from the web, then fills the series' glossary, summary, notes, style and fonts, and reports what it chose itself. Use when asked to set up, prepare or fill in a new series, its glossary or its fonts in Koharu.
---

# Set up a new series

You work in Koharu's window through its MCP server (the `koharu` tools). The user names:

- the series;
- the chapters to translate next (the **target chapters**);
- often, an older English translation of earlier chapters (the **old translation**): a folder of lettered page images, one folder per chapter.

The aim is that Send translates the target chapters consistently, with each other and with the old translation. Everything goes in through Koharu's tools, which save at once and keep a backup. Never edit Koharu's own files.

## 1. See what's there

- `list_series` with the series' name gives its ID, its chapters, and which have been read by OCR.
- `read_glossary` with that ID shows what's filled in already. Keep it: add to it, and change an English or a note that's there only if the user agrees.
- Tell the user your plan in a few lines: which chapters you'll read, what you'll fill in, and what you won't touch.

## 2. Facts from the web

If you can search the web, look up the original title, the author and artist, whether it's complete, any official English title, the setting, and the main cast's names in Japanese with their readings. Say where a fact came from when you use it.

## 3. The old translation, as text

Skip this without one. `scripts/ocr_english.ps1`, beside this file, reads its pages with Windows' own OCR into one text file, a line per page:

```powershell
powershell -ExecutionPolicy Bypass -File ocr_english.ps1 -Root "<the folder>" -Out "<a file.txt>"
```

Read that file in parts, and note name spellings and name order, honorifics kept or dropped, each recurring term's English, how each character talks, and each chapter's plot. Comic lettering makes this OCR noisy (*I* for *r* or *1*, *R* for *P* or *2*), so read through it. Where the translation has a word two ways, count them and take the more frequent. Ignore the translators' own notes and credits.

## 4. The target chapters' Japanese

For each target chapter:

1. Skip Detect and OCR if it has lines already. Otherwise `open_chapter`, then `run_pipeline` with `detection`, then `ocr`.
2. Check the OCR as `check-ocr` says, if the user wants the chapters ready to send as well. If not, only read: names matter most here, and `view_block` settles a doubtful one.
3. `read_chapter`, a few pages at a time, and list every name, nickname, form of address, place, group, rank, event and in-story term.

## 5. Match the Japanese to the English

- Most can be matched by context: the same scene in the old translation, or the place that explains the term.
- For one that can't, open the earlier chapter and read just the pages that explain it with `read_page_text`, which keeps nothing in the chapter. If the chapter has lines already, `find_text` finds the word without opening it.
- With no old translation of a word, use the official English, then the web's facts, then your own. Write names in plain Hepburn, with long vowels as the old translation writes them. Keep a list of what you chose yourself, for the report.

## 6. Fill in the series

**Glossary**, with `set_glossary`, all in one or two calls:

- Every person, nickname, place, group and in-story term in the target chapters. Leave out ordinary words.
- `japanese` has every way the lines write it, one per item. Leave out a short form that's also an ordinary word, such as a one-kanji given name: it would match lines that have nothing to do with it.
- `english` is the one spelling to use everywhere.
- A character's `note` says who they are, how they talk, what they call the others and what the others call them. A term's says what it is, when the English doesn't.
- `always_send` is for the few main characters, whom a line can be about without naming them.

**Text**, with `set_series_text`:

- `summary`: two or three sentences of who and where, nothing past the target chapters.
- `notes`: only what holds for every chapter: which English is official, who calls whom what, how to tell similar speakers apart.
- `style`: one rule a line: honorifics, name order, how in-story terms are written, spelling, ellipses and dashes, swearing, sound effects.
- `synopsis`: the user's personal notes, which are never sent. If you read an old translation, a line per chapter is useful there. Leave it alone if the user has written in it.

**Fonts**, with `set_series_fonts`:

- Look at five or six pages of the old translation from different chapters, since translation groups change letterers. Without one, ask the user which of their series it should look like, and take that series' `fonts` from `read_glossary`.
- `list_fonts` with a `search`, a part of a name or a kind such as `comic`, gives the names to use. Pick the closest for dialogue, thought, narration, sfx, background and offpanel. A kind left out letters in dialogue's.
- The series' fonts change no chapter by themselves. When the user wants them on a chapter that has lines, open it and call `apply_series_fonts`.

## 7. Check it

- `read_send_warnings` for each target chapter, without opening it. `names_not_in_glossary` lists what you missed: add the real names and terms, and leave ordinary words for the user to answer. `names_without_english` should be empty.
- `read_glossary` with a target chapter open says how many of its lines each entry comes up in. One you expected and that has none is written differently in the lines: look with `find_text`, and add that writing.
- `unload` to free the GPU.

## 8. Report

- What you added: characters, terms, texts and fonts.
- The English and the fonts you chose yourself, with nothing older to go by: these are what the user should look at first.
- For each target chapter, what you read or fixed, the flags you left, and the revision it ended at.
- What's left for the user: the flags, the words that look like names and aren't, and whether to turn on sending the series' text, which is theirs to decide.
