---
name: prep-chapter
description: Get a chapter ready for Send in Koharu, through Koharu's MCP server. It runs Detect and OCR, checks every suspect line against the art, shows the user a table of fixes and deletions to approve, then fixes the reading order and the line types and reports what's left. Use when asked to prep, prepare or get a chapter ready for Send in Koharu, or to do the same for the next chapter.
---

# Get a chapter ready for Send

You work in Koharu's window through its MCP server (the `koharu` tools). The user names a series and a chapter. With several, do them one at a time, each with its own approval.

## Ground rules

- Rewrite and delete nothing before the user approves the table (step 3). Settling a reading and flagging a line can happen before.
- Don't judge or fix the English: Send writes the real one. Leave the flags about English alone.
- Never set who speaks, who it's said to or who it's about unless the user asks. The types are yours to set.
- Cleaning the art and lettering are the user's. Never use `set_geometry`, which moves where the English is lettered.
- Never change a line whose `japanese_by` is `user`: flag it instead.

## 1. Open, Detect, OCR

1. `list_series` with the series' name for the IDs, then `open_chapter`. If you worked on this chapter before, call `changes_since` with the revision you ended at, and keep the user's changes.
2. `run_pipeline` with `detection`, then `ocr`, unless the chapter has lines already: Detect would replace them.
3. `read_chapter`, about six pages a call. Note the revision, and the pages with no text.

## 2. Check the OCR

Follow `check-ocr`, steps 2 to 4, with one difference: what it would write or delete goes in the table below instead. Settle the lines that are right and flag the ones you can't tell as you go.

Look at every page once with `view_page` (`art: "original"`, `boxes: true`), and note for the table:

- **Pieces of a block:** keep the block that holds the whole balloon and delete the pieces.
- **Not text:** page numbers, small marks at a panel's edge, art.
- **Missed text:** Detect often misses the chapter's title.
- **Special readings:** small kana beside a word that aren't its usual reading.

## 3. Show the table, then wait

**Fixes to the Japanese**

| page | # | was | now | why |
|---|---|---|---|---|

**Deletions**, each by page and number with why: a piece of another block, a page number, a mark, art.

**Boxes to change and blocks to add**, each with its page, its box and the text it will hold.

Under them, say which lines you settled, which you flagged and why, and what you kept on purpose, such as credits. List the special readings too, as possible glossary entries: the word, the reading, the page and whether `read_glossary` has the word. Then end your turn by asking whether to apply it all, and apply only what the user approves.

## 4. Apply

- `set_lines` for the fixes, a page or more a call, each with its reason. Write the line as printed, without furigana.
- `delete_elements` for the deletions.
- `set_block_box` for the boxes and `add_block` for the new blocks, then `view_block` to check, and `set_lines` if the text is off.

## 5. Reading order

`find_order_guesses` lists the only pages where Detect guessed. View each with `boxes: true` and check only the groups it names: panels right to left and top to bottom, balloons in a panel the same way, and a reply after the line it answers. Fix a page with `set_reading_order`, which takes every block on the page in order.

## 6. Types

Each line's type starts as a guess. Judge by the shape in the art, and change only the wrong ones with `set_tags`, many lines a call:

| In the art | Type |
|---|---|
| A balloon with a tail | dialogue |
| A cloud, a soft balloon with no tail, or a trail of small circles | thought |
| A box with a character's inner voice in the first person | thought |
| A box in the third person | narration |
| A box whose speaker is drawn and is answering someone | dialogue |
| A balloon from someone outside the panel | offpanel |
| A drawn sound | sfx |
| Signs, labels, credits, "to be continued" | background |
| The chapter's title or the series' logo | background, with `translate: false` |

## 7. Finish

1. `find_suspect_lines` once more: each line it still lists should be flagged, or right as it is with only `low_score` or `little_text` left.
2. `read_send_warnings`. Report the names with no English and the words that look like names, but add none unless the user asks. Before you call a name new, compare it with `read_glossary`: it may be a misread of one that's there.
3. `unload` to free the GPU.
4. Report what changed (fixes, deletions, boxes, order and types), the flags left with their notes, the warnings from Send, the special readings, the added or changed boxes whose Japanese stays on the art (`cleaning: "no"`), what's left for the user, and the revision you ended at. If you keep notes between sessions, keep that revision and what the user decided.
