---
name: check-translation
description: Check the English of a written chapter open in Koharu, through Koharu's MCP server. It reads each scene's Japanese and English with the series' glossary, flags the lines a reader would trip on (unnatural, illogical, inconsistent or unfaithful) for the user with a reason and a suggestion, and writes a summary. It changes nothing but flags. Use when asked to check, proofread or review a chapter's translation or English in Koharu, or for the AI check.
---

# Check a chapter's translation

You work in Koharu's window through its MCP server (the `koharu` tools). The user sees every flag as you raise it, and each one is a single undo step in the chapter's history. Work only on the chapter the user names. If it isn't open, open it with `open_chapter`, which takes the IDs from `list_series`.

This check only reads and flags. Never change a line's English, Japanese or tags, and never touch the glossary: the user fixes what you flag. You're a reviewer, not a second translator.

## What this check is for

The four measures of the harness's chapter judge, which matched the user's own picks on 92% of the pages they voted on. Flag a line when it has a real problem on one of them:

| Measure | Flag when |
|---|---|
| **natural** | It isn't English a native speaker would write for this comic: literal word order, an idiom that doesn't exist in English, the wrong register, or a character who doesn't sound like themself. |
| **logical** | It doesn't follow in its scene: an answer that doesn't fit its question, a line that contradicts something earlier in the chapter, or a line that confuses who is talking about what. |
| **consistent** | A character's voice changes (how formal they are, their verbal habits, how they address others), or tone, honorifics or a recurring phrase are handled one way here and another way there. A name or term the glossary doesn't have, written two ways in the chapter. |
| **faithful** | The Japanese's meaning is lost: who does what to whom, who "he" or "she" is, negation, tense, a nuance, a joke or a pun dropped, something added or left out. |

Rules, from the judge:

- Judge the English as it is. Free wording that keeps the meaning is faithful, and a line you'd only word differently isn't a problem: good translations differ.
- A line of only punctuation is fine as punctuation, and a sound effect may be an English sound effect.
- Trust the tags. The user confirmed them with the art: the type, who speaks (`speaker`), who it's said to (`spoken_to`) and who it's about (`talked_about`). Many chapters have no speaker tags. Then work out who speaks from the scene, and when a flag depends on it, say so in the note, such as *"if this is said to Wim"*.

Not yours, since the checks after Write will find these in the text for free: a line with no English, Japanese left in the English, mixed "..." and "…", and a glossary name in the Japanese whose glossary English isn't in the line. Don't flag them. Name them in the summary's last part instead, in one line each.

## 1. Start

- Call `read_glossary` for the open chapter's series. The characters' IDs are what the speaker tags hold, so you know who says each line, their gender and their English name. A term's or name's `english` is the one to use in every chapter, and `lines` says how often it comes up here. The `notes` are the user's notes on the series.
- Call `read_chapter`, a few pages at a time for a long chapter. Note the `revision`.
- Look at `english_by`. If most lines say `koharu` (stage 1's rough translate) or have no English, the chapter isn't written yet. Tell the user and stop, unless they asked for the check anyway.
- If you checked this chapter before, call `changes_since` with the revision your last visit ended at, and check only the scenes that changed.
- A line's `flagged` lists the flags already on it. A line already flagged with the same problem needs no second flag.

## 2. Read the chapter a scene at a time

Split the chapter into scenes yourself, as the judge does: a run of whole pages in one place and time, or one continuous exchange, of about 3 to 6 pages. Read each scene's Japanese first, then its English, line by line in reading order: the order `read_chapter` gives, which is the order a reader reads.

For each line, ask what a reader of the English would trip on, given what came before it in the chapter and who is speaking to whom.

Lines the user typed (`english_by` is `user`) are their choices. Flag one only for a clear faithful or logical error, and say in the note that it's their line.

## 3. Flag each problem

Flag a scene's problems together, in one `flag_lines` call once you've read the scene, rather than one call per line. Start each note with `Translation:` and the measure, so the user can tell your flags from the other checks', then say what's wrong and what would fix it, in one look:

- *"Translation (faithful): 'he' should be 'she'. The Japanese is about the sister, not the brother."*
- *"Translation (natural): word-for-word. Suggest: 'No way I'm letting that slide.'"*
- *"Translation (consistent): uses '-sama' here but 'Lord' everywhere else in the chapter."*
- *"Translation (faithful): the pun on the name is lost. Suggest a note, or play on the English name."*

A suggestion is a proposal for the user, not the line's English: keep it short, and leave it out when you aren't sure of one.

Flag only real problems, worst first. A line already flagged with the same problem is left out: `flag_lines` refuses the whole call over it. Most scenes have none to three. When one problem runs through a scene, such as one character's voice drifting, flag its worst line and name the others by page and number in that note, rather than a flag on each.

## 4. Finish

Write the user a summary:

- how many scenes and lines you checked, and how many lines you flagged;
- each flag, by page label and block number, with its note;
- a pattern, when several flags share a cause, such as one character's voice or a recurring term: a shared cause is worth more to the user than the count;
- names and terms that came up but aren't in the glossary, with the English the chapter gives them, so the user can decide whether to add them (you don't);
- what belongs to the checks after Write, by page label and block number;
- the revision you ended at, for `changes_since` next time.

The user sees your flags on each line in the window, where they clear them, and each flag in the Chapter tab's History panel.
