---
name: check-ocr
description: Check the Japanese that OCR read in the chapter open in Koharu, through Koharu's MCP server. It finds the suspect lines, looks at each box, gets a second OCR engine's reading, fixes the clear misreads as the agent with a reason, flags the rest for the user, and writes a summary. Use when asked to check, proofread or clean up a chapter's OCR or Japanese in Koharu.
---

# Check a chapter's OCR

You work in Koharu's window through its MCP server (the `koharu` tools). The user sees every change as you make it, and each one is a single undo step in the chapter's history, with your reason. Work only on the chapter the user names. If it isn't open, open it with `open_chapter`, which takes the IDs from `list_series`.

## 1. Start

- Call `read_chapter`, a few pages at a time for a long chapter. Note the `revision`.
- If you checked this chapter before, call `changes_since` with the revision your last visit ended at. Keep the user's fixes and don't redo them.
- A line's `japanese_by` says who wrote its Japanese. Never change a line that says `user`: flag it instead.

## 2. Get a second reading of every line

Read the whole chapter again with a second engine, one or a few pages per `read_with` call (at most 200 lines a call). Use the best engine that didn't read the chapter. Best first, as measured on a chapter checked by hand: `manga_ocr_ar`, `hayai_v2_7`, `manga_ocr`, `hayai`, `paddleocr_vl`, `baberu`. Start with `manga_ocr_ar`. If it read the lines, `read_with` refuses it, so take `hayai_v2_7`. The others are backups: on a line the two readings still leave unclear, read it again with the next engine down for a third opinion. The engine loads on the first call, which can take a minute. It stays loaded until you call `unload` (or `unload_engine` when Koharu's Pipeline tools are off, which frees this engine alone), and loading another engine unloads it.

`read_with` writes nothing to the chapter. Each line comes back with its reading and whether it `agrees` with the line's Japanese.

## 3. Find the suspect lines

Call `find_suspect_lines`. Each line comes with its reasons:

| Reason | What it usually means |
|---|---|
| `engines_disagree` | The second engine read it differently. Often a misread kanji or kana, or a dropped or extra character. |
| `low_score` | Detect was unsure. Often a sweat mark or a bit of art, not text. |
| `no_japanese` | Letters or digits only. It's English already, or misread art. |
| `empty`, `placeholder` | OCR read nothing, or wrote a glyph or token for what it couldn't read. |
| `odd_characters` | Characters Japanese text doesn't use. Almost always a misread. |
| `repeated` | The model looped. |
| `little_text` | Little text for a big box. OCR may have read only part of it. |
| `overlaps` | Most of its box is inside another block's, which it names. Detect gave the whole bubble and pieces of it, and Send would translate the text twice. |

A doubt you've answered doesn't come back: `low_score` goes once the Japanese is yours or the user's, and `engines_disagree` goes once the Japanese changes or you settle it (step 4).

## 4. Look at each suspect line and decide, a page at a time

Go page by page. Look at each of the page's suspect lines with `view_block`, which shows the box cut from the original art, and decide what each needs. Then write the page's fixes in one `set_lines` call and its flags in one `flag_lines` call, rather than one call per line: each call costs a round trip, and each line is still its own undo step with its own reason.

- **Clear misread.** You can read the Japanese in the crop with confidence, and it differs from the line. Fix it in the page's `set_lines`, as an edit with `field: "japanese"` and a short `reason` that says how you know, such as *"crop and manga-ocr agree: 〜 not ー"*. Write the line as it's printed: no furigana, and the line breaks don't matter. Fix only the Japanese, never the English or the tags.
- **Right as it is.** The crop shows the line's Japanese, and the second engine is the one wrong. Leave the Japanese, and call `settle_readings` with the line's ID, so it isn't listed as `engines_disagree` again. That doesn't mark the line reviewed, which stays the user's.
- **A piece of another block** (`overlaps`). Look at the page with `view_page` and `boxes=true`. If the block it names holds the whole text, list the pieces for the user and delete them with `delete_elements` only after they say yes. Until then, flag one of them.
- **Not sure.** The crop is hard to read, the two engines disagree and neither looks right, or the line looks like art rather than text. Flag it in the page's `flag_lines`, with a note the user can act on in one look. Give what's unsure and the candidate readings, such as *"kanji unclear: 魔 or 磨?"* or *"looks like art, not text: type not_text?"*.
- **The box is wrong** (often `little_text`, or a crop that cuts the text off). Give the block a new box with `set_block_box`, in page pixels as `read_chapter`'s boxes are. It leaves the Japanese as it was, so look again with `view_block` or `read_with`, then fix it in the page's `set_lines`. Don't use `set_geometry` for this: it moves where the English is lettered.
- **Text that Detect missed.** The crop or `view_page` shows Japanese outside every box. Add a block with `add_block` only when you're sure it's a line of text: give the page and a box around the text in page pixels. Otherwise flag the nearest line and say where the missed text is.

A line that's already flagged with the same doubt needs no second flag: `flag_lines` refuses the whole call over it, so leave it out. Call `settle_readings` once for the page's settled lines too.

## 5. Finish

- Call `find_suspect_lines` once more: it should list only what's still open, each line fixed, settled or flagged.
- Call `unload` to free the GPU: it unloads the second engine and Koharu's other models with it. If Koharu has no `unload` tool (its Pipeline tools are off), call `unload_engine`.
- Write the user a summary:
  - how many lines you checked, fixed and flagged;
  - each fixed line, by page label and block number, with the old and new Japanese;
  - each flagged line, by page label and block number, with its note;
  - the revision you ended at, for `changes_since` next time.

The user sees your changes in the Chapter tab's History panel, and your flags on each line in the window, where they clear them.
