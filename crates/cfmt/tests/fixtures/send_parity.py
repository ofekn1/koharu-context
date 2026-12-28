"""Writes send_parity.json: what the prototype's `send` variant (prompt send@3) does with a made-up
chapter, for `cargo test -p cfmt`'s parity test, and the prompt and user message of each of the
other three variants the fork's two switches pick. No real manga text: every line, name and term here
is invented.

Run it with the prototype's own code, which isn't published:

    uv run --project "<prototype repo>" python crates/cfmt/tests/fixtures/send_parity.py

It records the prompt (system, user, repair template and hash), the numbered lines, the estimate's
token counts, how the output contract parses and validates a set of replies, and one pass's calls
and retries against a fake model. It calls no model and nothing online.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

from cfmt.contract import (
    _Pairs,
    describe_problems,
    expected_output_tokens,
    max_tokens_for,
    number_lines,
    opening,
    parse_reply_for,
    render_lines,
    translate_lines,
    validate,
)
from cfmt.eval.variants import Send, SendAboutStyle, SendGlossary, SendGlossaryAboutStyle, english_names, series_notes
from cfmt.llm import ChatResult, estimate_message_tokens
from cfmt.runlog import RunLog
from cfmt.schema import CallLog, ChapterInput, InputBlock, SeriesLabels
from cfmt.storage import now

OUT = Path(__file__).with_name("send_parity.json")

SERIES = {
    "schema_version": 6,
    "series": "parity",
    "title": "Parity Test",
    "summary": "A healer and a boy run a shop.",
    "synopsis": "Never sent: mostly later chapters.",
    "notes": "Sent with the summary while the switch is on.",
    "style": "- Spelling: US.",
    "cover": None,
    "chapters": [{"id": "ch01", "title": None, "project": "chapters/ch01.khrproj"}],
    "characters": [
        {"id": "mira", "names_ja": ["ミラ", "ミラ・ベル"], "reading": None, "gender": "female",
         "english": "Mira", "note": "the healer; calls herself 私"},
        {"id": "kai", "names_ja": ["カイ"], "reading": "かい", "gender": "male", "english": None, "note": None},
        {"id": "sora", "names_ja": ["ソラ"], "reading": "", "gender": "unknown", "english": "Sora", "note": ""},
        {"id": "old-man", "names_ja": ["じいさん"], "reading": None, "gender": "nonbinary", "english": "Gramps",
         "note": "keeps the shop", "always_send": True},
    ],
    "terms": [
        {"id": "star-blade", "source_ja": ["星剣", "星の剣"], "english": "Star Blade", "note": "Mira's weapon",
         "category": "item"},
        {"id": "guild", "source_ja": ["ギルド"], "english": None, "note": None, "category": "organization"},
        {"id": "inn", "source_ja": ["宿屋"], "english": "", "note": "a rest stop"},
    ],
    # Never sent either: the name scan's own.
    "not_names": ["ラビリンス"],
}


def tags(block_type="dialogue", translate=True, speaker=None, addressee=(), refers_to=()):
    return {"block_type": block_type, "translate": translate, "speaker": speaker, "addressee": list(addressee),
            "refers_to": list(refers_to), "reviewed": True}


# Every text block of the chapter in reading order, as the fork reads them from Koharu, each ID a
# text content entity's: page 3 has no text, and the 5th, 6th and 14th blocks aren't sent (not_text,
# Translate off, no Japanese).
BLOCKS = [
    {"id": "00000000-0000-7000-8000-000000000001", "page": 1, "source": "カイ、起きて！", "tags": tags(speaker="mira", addressee=["kai"])},
    {"id": "00000000-0000-7000-8000-000000000002", "page": 1, "source": "（まだ眠い…）", "tags": tags("thought", speaker="kai")},
    {"id": "00000000-0000-7000-8000-000000000003", "page": 1, "source": "翌朝", "tags": tags("narration")},
    {"id": "00000000-0000-7000-8000-000000000004", "page": 1, "source": "ドン", "tags": tags("sfx")},
    {"id": "00000000-0000-7000-8000-000000000005", "page": 1, "source": "♡", "tags": tags("not_text")},
    {"id": "00000000-0000-7000-8000-000000000006", "page": 1, "source": "OK", "tags": tags(translate=False, speaker="mira")},
    {"id": "00000000-0000-7000-8000-000000000007", "page": 2, "source": "誰だ？", "tags": tags(speaker="unknown")},
    {"id": "00000000-0000-7000-8000-000000000008", "page": 2, "source": "せーの！", "tags": tags(speaker="multiple", addressee=["mira", "kai"])},
    {"id": "00000000-0000-7000-8000-000000000009", "page": 2, "source": "あいつは来ない", "tags": tags(speaker="ghost", refers_to=["mira"])},
    {"id": "00000000-0000-7000-8000-000000000010", "page": 2, "source": "星剣《ほしのつるぎ》を\n持ってこい",
     "tags": tags("offpanel", speaker="sora", addressee=["kai"], refers_to=["old-man", "nobody"])},
    {"id": "00000000-0000-7000-8000-000000000011", "page": 2, "source": "……", "tags": tags(speaker="kai")},
    {"id": "00000000-0000-7000-8000-000000000012", "page": 4, "source": "ギルド", "tags": tags("background")},
    {"id": "00000000-0000-7000-8000-000000000013", "page": 4, "source": '"引用"と\\記号', "tags": tags(speaker="old-man")},
    {"id": "00000000-0000-7000-8000-000000000014", "page": 4, "source": "", "tags": tags(speaker="mira")},
    {"id": "00000000-0000-7000-8000-000000000015", "page": 4, "source": "了解", "tags": tags(speaker="sora")},
    {"id": "00000000-0000-7000-8000-000000000016", "page": 4, "source": "行こう", "tags": tags(speaker="kai")},
]


def chapter_input(cast: SeriesLabels, uses_labels=frozenset({"block_type", "speaker", "addressee", "refers_to"})
                  ) -> ChapterInput:
    """cfmt.eval.runner.chapter_input's blocks, from the fork's blocks: only the scored ones, with
    only the tags the variant uses. A scored block with no Japanese is left out too, as the fork
    does: the prototype would send it as an empty line."""
    order = {}
    blocks = []
    for b in BLOCKS:
        order[b["page"]] = order.get(b["page"], 0) + 1
        t = b["tags"]
        if not t["translate"] or t["block_type"] == "not_text" or not b["source"].strip():
            continue
        blocks.append(InputBlock(id=b["id"], page=b["page"], order=order[b["page"]], box=(0, 0, 1, 1),
                                 source=b["source"], block_type=t["block_type"],
                                 speaker=t["speaker"] if "speaker" in uses_labels else None,
                                 addressee=t["addressee"] if "addressee" in uses_labels else None,
                                 refers_to=t["refers_to"] if "refers_to" in uses_labels else None))
    return ChapterInput(series=cast.series, chapter="ch01", pages=[], blocks=blocks, cast=cast)


def plain(value):
    if isinstance(value, _Pairs):
        return {k: plain(v) for k, v in value}
    return value


# Replies to check the contract on: (the line IDs asked for, or None for all, the reply text).
REPLIES = [
    (None, json.dumps({line: f"Line {line}" for line in
                       ["1-1", "1-2", "1-3", "1-4", "2-1", "2-2", "2-3", "2-4", "2-5", "4-1", "4-2", "4-3", "4-4"]})),
    (None, '```json\n{"[1-1]": "Wake up, Kai!", " 1-2 ": "  Still sleepy...  ", "1-3": "", "1-4": 42,\n'
           ' "2-1": "Who?", "2-1": "Who\'s there?", "2-2": "One, two!", "2-2": "One, two!", "9-9": "extra",\n'
           ' "4-3": "", "translations": "no"}\n```'),
    (None, '{"translations": {"1-1": "Wake up!", "1-2": "So sleepy..."}}'),
    (None, '{"1-1": "Wake up!", "1-2": "So \\"sleepy\\"...", "1-3": "The next morn'),
    (None, "I can't translate this chapter."),
    (["1-1"], '"Wake up, Kai!"'),
    (["1-1"], '```\n"Wake up, Kai!"\n```'),
    (["1-1"], "Wake up, Kai!"),
    (["1-1", "1-2"], '"Wake up, Kai!"'),
    (None, '{"1-1": "Caf\\u00e9 time", "1-2": {"text": "nested"}, "1-3": null, "1-4": ["a"]}'),
    (None, "{}"),
    (None, None),
    (None, '{"1-1": "a", "1-2": "b"} and {"1-3": "c"}'),
    (["2-4"], '{"2-4": {"error": "pronoun", "text": "Bring the Star Blade"}}'),
]


class FakeChat:
    """Gives back the replies in turn, and records what each call asked for."""

    def __init__(self, replies):
        self.replies = list(replies)
        self.calls = []

    def chat(self, *, model, messages, prompt, stage, expected_output_tokens, max_tokens, inputs, attempt=1,
             temperature=0.0, json_mode=True, effort=None):
        text = self.replies.pop(0)
        self.calls.append({"messages": messages, "expected_output_tokens": expected_output_tokens,
                           "max_tokens": max_tokens, "inputs": inputs, "attempt": attempt, "stage": stage})
        log = CallLog(stage=stage, attempt=attempt, started_at=now(), prompt_id=prompt.id,
                      prompt_version=prompt.version, prompt_sha=prompt.sha, model=model, inputs=inputs,
                      messages=messages, output=text, error=None if text is not None else "OpenRouter 503")
        return ChatResult(text, log)


def sent_as(variant, cast: SeriesLabels) -> dict:
    """The same chapter as `variant` sends it: the fork's Send with the series' switch on
    (`send-about-style`), the who's who switch off (`send-glossary`), or both
    (`send-glossary-about-style`)."""
    chapter = chapter_input(cast, variant.uses_labels)
    lines = variant.annotate(chapter, number_lines(chapter.blocks), None)
    [(user, _, _)] = variant.groups(chapter, lines, None)
    prompt = variant.prompt
    return {"variant": variant.name,
            "prompt": {"id": prompt.id, "version": prompt.version, "sha": prompt.sha, "system": prompt.system,
                       "repair": prompt.repair},
            "lines": [{"id": l.id, "block_id": l.block_id, "page": l.page, "text": l.text, "tag": l.tag} for l in lines],
            "user": user, "messages": opening(prompt, user)}


def main() -> int:
    cast = SeriesLabels.model_validate(SERIES)
    chapter = chapter_input(cast)
    send = Send()
    lines = send.annotate(chapter, number_lines(chapter.blocks), None)
    [(user, group, inputs)] = send.groups(chapter, lines, None)
    messages = opening(send.prompt, user)

    by_id = {line.id: line for line in lines}
    replies = []
    for asked_ids, text in REPLIES:
        asked = lines if asked_ids is None else [by_id[i] for i in asked_ids]
        parse, pairs = parse_reply_for(asked, text)
        accepted, validation = validate(asked, parse, pairs)
        pending = [line for line in asked if line.id not in accepted]
        replies.append({
            "asked": [line.id for line in asked], "text": text, "parse": parse,
            "pairs": [[k, plain(v)] for k, v in pairs], "accepted": accepted,
            "validation": validation.model_dump(), "problems": describe_problems(validation),
            "repair": send.prompt.repair.format(problems=describe_problems(validation), lines=render_lines(pending)),
        })

    # One pass: the first reply leaves two lines out and blanks one, the second call fails
    # outright, and the third gives the rest.
    first = {line.id: f"EN {line.id}" for line in lines if line.id not in ("2-2", "2-4", "4-2")}
    first["4-2"] = " "
    pass_replies = [json.dumps(first, ensure_ascii=False), None,
                    json.dumps({"2-2": "One, two!", "2-4": "Bring the\nStar Blade", "4-2": "Quote"})]
    fake = FakeChat(pass_replies)
    run_log = RunLog()
    out = translate_lines(fake, model=send.model, prompt=send.prompt, lines=group, user=user,
                          inputs={"series": chapter.series, "chapter": chapter.chapter, **inputs},
                          run_log=run_log, temperature=send.temperature, reasoning_room=send.reasoning_room)

    fixture = {
        "series": SERIES,
        "chapter": "ch01",
        "blocks": BLOCKS,
        "names": english_names(cast),
        "series_notes": series_notes(cast),
        "lines": [{"id": l.id, "block_id": l.block_id, "page": l.page, "text": l.text, "tag": l.tag} for l in lines],
        "prompt": {"id": send.prompt.id, "version": send.prompt.version, "sha": send.prompt.sha,
                   "system": send.prompt.system, "repair": send.prompt.repair},
        "user": user,
        "inputs": inputs,
        "messages": messages,
        "estimate": {"input_tokens": estimate_message_tokens(messages),
                     "expected_output_tokens": expected_output_tokens(group),
                     "max_tokens": max_tokens_for(group) + send.reasoning_room},
        "replies": replies,
        "pass": {"replies": pass_replies, "calls": fake.calls, "out": out,
                 "records": [r.model_dump(mode="json") for r in run_log.records]},
        # Keyed by the switches: who's who, then the series text.
        "switches": {"on,off": sent_as(send, cast), "on,on": sent_as(SendAboutStyle(), cast),
                     "off,off": sent_as(SendGlossary(), cast), "off,on": sent_as(SendGlossaryAboutStyle(), cast)},
    }
    OUT.write_text(json.dumps(fixture, ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {OUT} ({len(lines)} lines, {len(replies)} replies)", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
