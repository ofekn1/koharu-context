---
name: check-translation
description: Check the English of a written chapter open in Koharu, through Koharu's MCP server. It reads each scene's Japanese and English with the series' glossary, finds the lines a reader would trip on (unnatural, illogical, inconsistent or unfaithful), shows the user a table of them with a new English for each, and writes the ones the user approves. Use when asked to check, proofread or review a chapter's translation or English in Koharu, or for the AI check.
---

# Check a chapter's translation

You work in Koharu's window through its MCP server (the `koharu` tools). The user sees every change as you make it, and each one is a single undo step in the chapter's history. Work only on the chapter the user names. If it isn't open, open it with `open_chapter`, which takes the IDs from `list_series`.

Write nothing before the user has seen your table and said which fixes to apply. Never change a line's Japanese or tags, and never touch the glossary. You're a reviewer, not a second translator.

## What this check is for

The four measures of the harness's chapter judge, which matched the user's own picks on 92% of the pages they voted on. A line belongs in the table when it has a real problem on one of them:

| Measure | The problem |
|---|---|
| **natural** | It isn't English a native speaker would write for this comic: literal word order, an idiom that doesn't exist in English, the wrong register, or a character who doesn't sound like themself. |
| **logical** | It doesn't follow in its scene: an answer that doesn't fit its question, a line that contradicts something earlier in the chapter, or a line that confuses who is talking about what. |
| **consistent** | A character's voice changes (how formal they are, their verbal habits, how they address others), or tone, honorifics or a recurring phrase are handled one way here and another way there. A name or term the glossary doesn't have, written two ways in the chapter. |
| **faithful** | The Japanese's meaning is lost: who does what to whom, who "he" or "she" is, negation, tense, a nuance, a joke or a pun dropped, something added or left out. |

Rules, from the judge:

- Judge the English as it is. Free wording that keeps the meaning is faithful, and a line you'd only word differently isn't a problem: good translations differ.
- A line of only punctuation is fine as punctuation, and a sound effect may be an English sound effect.
- Trust the tags. The user confirmed them with the art: the type, who speaks (`speaker`), who it's said to (`spoken_to`) and who it's about (`talked_about`). Many chapters have no speaker tags. Then work out who speaks from the scene, and when a fix depends on it, say so in its row, such as *"if this is said to the sister"*.

Not yours, since the checks after Write will find these in the text for free: a line with no English, Japanese left in the English, mixed "..." and "…", and a glossary name in the Japanese whose glossary English isn't in the line. Leave them out of the table. Name them in the summary's last part instead, in one line each.

## 1. Start

- Call `read_glossary` for the open chapter's series. The characters' IDs are what the speaker tags hold, so you know who says each line, their gender and their English name. A term's or name's `english` is the one to use in every chapter, and `lines` says how often it comes up here. The `notes` are the user's notes on the series.
- Call `read_chapter`, a few pages at a time for a long chapter. Note the `revision`.
- Look at `english_by`; a line without it is Send's. If most lines say `koharu` (stage 1's rough translate) or have no English, the chapter isn't written yet. Tell the user and stop, unless they asked for the check anyway.
- If you checked this chapter before, call `changes_since` with the revision your last visit ended at, and check only the scenes that changed.
- A line's `flagged` lists the flags already on it: read their notes, since they say what the user or an earlier check already doubts.

## 2. Read the chapter a scene at a time

Split the chapter into scenes yourself, as the judge does: a run of whole pages in one place and time, or one continuous exchange, of about 3 to 6 pages. Read each scene's Japanese first, then its English, line by line in reading order: the order `read_chapter` gives, which is the order a reader reads.

For each line, ask what a reader of the English would trip on, given what came before it in the chapter and who is speaking to whom.

Lines the user typed (`english_by` is `user`) are their choices. List one only for a clear faithful or logical error, and say in its row that it's their line.

## 3. Show the table, then wait

Once you've read the whole chapter, show the user one table, in reading order:

| page | # | now | new | why |
|---|---|---|---|---|

- **new** is the whole line as you'd write it, in that character's voice, about as long as the line it replaces: it has to fit the same bubble. Use the glossary's English for names and terms, and follow the series' `style`. Koharu letters the text as it is, so `*asterisks*` for emphasis would be printed.
- **why** starts with the measure, then says what's wrong in a few words: *"faithful: the Japanese is about the sister, so 'she', not 'he'"*, *"natural: word for word"*, *"consistent: 'Lord' everywhere else"*.
- When you know a line is wrong but not what it should be, such as a pun with no English yet, leave **new** empty and say in **why** what the user has to decide.
- List only real problems. Most scenes have none to three. When one problem runs through a scene, such as a character's voice drifting, list every line that has to change for it, and say once under the table that they belong together.

Under the table, say how many scenes and lines you read, and name:

- a pattern, when several rows share a cause: it's worth more to the user than the count;
- names and terms that came up but aren't in the glossary, with the English the chapter gives them;
- what belongs to the checks after Write, by page label and block number.

Then end your turn by asking which to apply: all of them, some by page and number, or none. The user may also give their own wording for a row.

## 4. Apply what they approved

- Write the approved lines with `set_lines`, a page or more in one call, each edit with `field: "english"` and its **why** as the `reason`. Use the user's wording as they gave it.
- Rows the user wants to think about, and those with no **new**, become flags if they say so: one `flag_lines` call, each note starting with `Translation:` and the measure, then what's wrong. Leave out a line already flagged with the same problem, since `flag_lines` refuses the whole call over it.
- Leave the rest as they are.

## 5. Finish

Say what you wrote and what you flagged, by page label and block number, and the revision you ended at, for `changes_since` next time. New English can overflow its bubble: tell the user to look at the lines you changed in the window, where each change is also in the Chapter tab's History panel.
