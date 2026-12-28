---
name: check-lettering
description: Check the lettering of the chapter open in Koharu by eye, through Koharu's MCP server. It compares each page as Koharu letters it with the original art, flags bad line breaks, Japanese left on the art and text in the wrong place for the user, and writes a summary. It changes nothing but flags. Use when asked to check, proof or look over a chapter's lettering, typesetting or finished pages in Koharu.
---

# Check a chapter's lettering

You work in Koharu's window through its MCP server (the `koharu` tools). The user sees every flag as you raise it, and each one is a single undo step in the chapter's history. Work only on the chapter the user names. If it isn't open, open it with `open_chapter`, which takes the IDs from `list_series`.

This check only looks and flags. Never change a line's English, Japanese, tags or typography, and never add or delete a block: the user fixes what you flag.

## What this check is for

What a reader sees on the lettered page that the app's own checks can't:

| Problem | What it looks like |
|---|---|
| **Bad line break** | A word split across two lines with a hyphen Koharu added (*re-member*, *every-thing*), a name or a short phrase broken apart, one short word alone on the last line, or a break that changes how the line reads. A hyphen that's in the English itself, such as an honorific (*-kun*) or *well-known*, is not a split, but a stutter left alone on a line (*S-* above *sorry*) is. |
| **Japanese left on the art** | Japanese in a bubble or caption box that has no English over it, or Japanese still showing under or around the English where cleanup didn't erase it all. |
| **Text in the wrong place** | English that crosses its bubble's edge onto the art, sits in a different bubble than its Japanese did, covers a face or an important part of the art, or runs into another bubble's English. Two blocks that letter the same words twice or print on top of each other, often where OCR read one bubble as several overlapping boxes. Lines in a bubble lettered in a different order than the Japanese reads. |
| **Art erased that should stay** | Lettering in the art that was already English (*STOP!!*, *TO BE CONTINUED*), erased by cleanup and lettered again smaller. |

Not yours: text that overflows or shrank too small (the overflow check reads it from the renderer), and Japanese left in the English text or a line with no English, which shows as an empty bubble (the checks after Write find those in the text). Don't flag them, since those checks own their flags. If you see one, name it in the summary's last part, in one line.

## 1. Start

- Call `read_chapter` with `boxes=true`, a few pages at a time for a long chapter. Note the `revision`.
- Look at `english_by`; a line without it is Send's. If most lines say `koharu` (stage 1's rough translate) or have no English, the chapter isn't written yet, and its lettering will change. Tell the user and stop, unless they asked for the check anyway.
- If you checked this chapter before, call `changes_since` with the revision your last visit ended at, and check only the pages that changed.
- A line's `flagged` lists the flags already on it. A line already flagged with the same problem needs no second flag.

## 2. Look at each page

For each page, call `view_page` twice:

1. `art: "original"`, to see where the Japanese was and what the art looks like.
2. `art: "lettered"`, to see the English as Koharu letters it.

Leave `boxes` off: the boxes and their numbers cover the first letters of a line, which is where a bad break shows. Find which block a piece of English belongs to from `read_chapter`'s `box` (page pixels) times the answer's `scale`, or from the English itself. Call `view_page` lettered with `boxes: true` only when two blocks sit too close to tell apart.

Compare the two. Go bubble by bubble in reading order: is every bubble and caption that held Japanese now in English, and does each English line sit where its Japanese did? A page with no lines still gets its original view, in case Detect missed a bubble.

`read_chapter` gives hints before you look: blocks on one page with the same English, or with boxes that mostly overlap, usually letter on top of each other.

The whole page is shrunk to 1024 px on its longer side, so small lettering may be too small to judge. Don't guess: call `view_page` lettered again with a `region`, the bubble's `box` from `read_chapter` with some room around it (about half its size each way), to see it enlarged. A region shows a break, a stray hyphen or Japanese under the English up close. Do this for each bubble you can't read at page scale, and keep a region's picture to a few bubbles. With a region, a box's place on the picture is its page position minus the region's `x` and `y`, times `scale`. Say in the summary which bubbles you could only judge through a region, and which stayed too small even then. `view_block` shows only the original art, so it can't show the lettering.

## 3. Flag each problem

Flag the line each problem belongs to, a page's flags together in one `flag_lines` call once you've looked at the page, rather than one call per line. Start each note with `Lettering:`, so the user can tell your flags from `check-ocr`'s, and say what to fix in one look:

- *"Lettering: line break splits 'every-thing' across two lines"*
- *"Lettering: English runs past the bubble's right edge onto the art"*
- *"Lettering: Japanese still visible under the English, cleanup missed the top line"*

For Japanese left in a bubble or caption that has no block, flag the nearest line and say where the Japanese is, such as *"Lettering: the small bubble above this one is still in Japanese, no block there"*.

When several blocks letter over each other, flag one of them only, the one to keep, and name the others by number in its note.

Japanese left on signs, objects or sound effects outside every block is often meant to stay. Don't flag it. List it in the summary, by page, so the user can decide.

## 4. Finish

Write the user a summary:

- how many pages you checked, and how many lines you flagged;
- each flag, by page label and block number, with its note;
- a pattern, when most flags are the same kind, such as split words on text over the art rather than in bubbles: a shared cause is worth more to the user than the count;
- Japanese left on signs, objects or sound effects, by page, that you didn't flag, including an SFX translated in one place but left in Japanese beside it;
- the printed page numbers that cleanup erased, if any;
- the bubbles you judged only through a region, and those too small even in one;
- problems you saw that belong to other checks (an empty bubble, overflow), by page label and block number;
- the revision you ended at, for `changes_since` next time.

The user sees your flags on each line in the window, where they clear them, and each flag in the Chapter tab's History panel.
