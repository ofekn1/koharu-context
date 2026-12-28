//! The checks behind the MCP server's `find_suspect_lines`: which lines
//! OCR may have misread, for an agent to look at with `view_block`. Each check is cheap and
//! offline, and works on the chapter as `read_chapter` gives it ([`agent::read`]), so the agent and
//! the checks see the same lines and numbers.
//!
//! The checks: Koharu's doubts ([`tags::flags`]), empty or placeholder text, characters Japanese
//! text doesn't use, a model's loop, little text for a big box, and a second OCR engine reading
//! the line differently once `read_with` has read it, and a box that lies mostly inside another
//! block's.
//!
//! A doubt the agent has answered doesn't come back: Detect's low score once the Japanese
//! is a person's or an agent's, and a second reading once it's settled or the Japanese it read
//! against has changed (the app drops those).

use std::collections::HashMap;

use koharu_scene::EntityId;
use serde::Serialize;

use crate::{
    agent::{ReadLine, ReadPage},
    flags::LineFlag,
    tags::{self, BlockType, Flag},
};

/// What OCR models put where they couldn't read a glyph. The pipeline turns a line of nothing but
/// these into an ellipsis, so one left in a line is in among other text.
const PLACEHOLDER_GLYPHS: [char; 5] = ['☐', '□', '▢', '▣', '\u{FFFD}'];
/// Tokens a model's vocabulary leaks when it fails.
const PLACEHOLDER_TOKENS: [&str; 6] = ["<unk>", "[unk]", "<|", "|>", "<s>", "</s>"];
/// A character repeated this many times in a row is a model's loop, outside these.
const SINGLE_LOOP: usize = 10;
/// A run of 2 to [`LONGEST_LOOP`] characters repeated this many times in a row is a model's loop.
const CHUNK_LOOP: usize = 4;
const LONGEST_LOOP: usize = 8;
/// Characters a line legitimately holds many of in a row: long vowels, dots, dashes, small tsu and
/// marks.
const DRAWN_OUT: [char; 16] = [
    'ー', '〜', '～', '…', '‥', '・', 'っ', 'ッ', '!', '！', '?', '？', '─', '━', '-', '.',
];
/// A box with room for this many times its characters, at the chapter's usual character size, has
/// little text for its size. Its room must also be at least [`LITTLE_TEXT_ROOM`] characters.
const LITTLE_TEXT_RATIO: f64 = 8.0;
const LITTLE_TEXT_ROOM: f64 = 8.0;
/// The chapter's usual character size needs this many lines to go by.
const SIZE_SAMPLE: usize = 5;
/// A box with this share of its area inside another block's on the page is a piece of that block:
/// Detect gave the whole bubble and parts of it, and Send would translate the text twice.
const OVERLAP_SHARE: f64 = 0.6;

/// A second OCR engine's reading of a line, which `read_with` holds and never writes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Reading {
    pub engine: String,
    pub text: String,
    /// The agent looked and the line's Japanese is right (`settle_readings`): the reading stays
    /// listed, and no longer counts as a disagreement.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub settled: bool,
}

/// Why a line is suspect.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "check", rename_all = "snake_case")]
pub enum Reason {
    /// Detect scored it low: often a sweat mark or a bit of art.
    LowScore,
    /// Letters or digits but no Japanese, on a line still to be translated.
    NoJapanese,
    /// No text at all.
    Empty,
    /// A glyph or token an OCR model writes when it can't read something.
    Placeholder,
    /// Characters Japanese manga text doesn't use, such as Hangul, Cyrillic or accented letters.
    OddCharacters { characters: String },
    /// The same few characters over and over: a model's loop.
    Repeated { text: String },
    /// The box has room for about `room` characters at the chapter's usual size, but holds only
    /// `characters`: OCR may have read part of it.
    LittleText { characters: usize, room: usize },
    /// Another OCR engine read the line differently.
    EnginesDisagree { engine: String, reading: String },
    /// Most of its box (`share`, from 0 to 1) is inside block `number`'s on the same page: likely
    /// a piece of that block's text, read twice.
    Overlaps {
        number: usize,
        id: EntityId,
        share: f64,
    },
}

/// A suspect line, by `read_chapter`'s page and block numbers.
#[derive(Clone, Debug, Serialize)]
pub struct Suspect {
    pub page: EntityId,
    pub page_label: String,
    pub number: usize,
    pub id: EntityId,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub japanese: String,
    pub reasons: Vec<Reason>,
    /// The second readings its reasons don't give: those that agree with the line, and those
    /// settled.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub readings: Vec<Reading>,
    /// Flags already raised on it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flagged: Vec<LineFlag>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#box: Option<[i64; 4]>,
}

/// The suspect lines in `pages`, in reading order. Lines the user reviewed are left out unless
/// `reviewed` is set. The usual character size is the median over every line given.
pub fn find(
    pages: &[ReadPage],
    readings: &HashMap<EntityId, Vec<Reading>>,
    reviewed: bool,
) -> Vec<Suspect> {
    let size = usual_size(pages.iter().flat_map(|page| &page.lines));
    let mut suspects = Vec::new();
    for page in pages {
        for line in &page.lines {
            if line.reviewed && !reviewed {
                continue;
            }
            let read = readings.get(&line.id).cloned().unwrap_or_default();
            let mut reasons = reasons(line, size, &read);
            reasons.extend(overlaps(line, &page.lines));
            if reasons.is_empty() {
                continue;
            }
            suspects.push(Suspect {
                page: page.page,
                page_label: page.label.clone(),
                number: line.number,
                id: line.id,
                kind: line.kind,
                japanese: line.japanese.clone(),
                reasons,
                readings: read
                    .into_iter()
                    .filter(|reading| !disagrees(reading, line))
                    .collect(),
                flagged: line.flagged.clone(),
                r#box: line.r#box,
            });
        }
    }
    suspects
}

fn disagrees(reading: &Reading, line: &ReadLine) -> bool {
    !reading.settled && !agrees(&reading.text, &line.japanese)
}

fn reasons(line: &ReadLine, size: Option<f64>, readings: &[Reading]) -> Vec<Reason> {
    let not_text = line.kind == BlockType::NotText.name();
    let text = line.japanese.trim();
    let mut reasons = Vec::new();
    // A doubt already answered isn't one any more: by the block's type or Translate, or, for
    // Detect's score, by Japanese a person or an agent wrote in place of OCR's.
    let rewritten = matches!(line.japanese_by.as_deref(), Some("user" | "agent"));
    for flag in &line.flags {
        match flag {
            Flag::LowScore if !not_text && !rewritten => reasons.push(Reason::LowScore),
            Flag::NoJapanese if !not_text && !line.no_translate => {
                reasons.push(Reason::NoJapanese);
            }
            Flag::LowScore | Flag::NoJapanese => {}
        }
    }
    if text.is_empty() {
        if !not_text {
            reasons.push(Reason::Empty);
        }
    } else {
        if placeholder(text) {
            reasons.push(Reason::Placeholder);
        }
        let odd = odd_characters(text);
        if !odd.is_empty() {
            reasons.push(Reason::OddCharacters { characters: odd });
        }
        if line.kind != BlockType::Sfx.name()
            && let Some(text) = repeated(text)
        {
            reasons.push(Reason::Repeated { text });
        }
        if let (Some(size), Some(area)) = (size, line.r#box)
            && sized(line.kind)
        {
            let characters = visible(text);
            let room = (area[2] * area[3]) as f64 / (size * size);
            if room >= LITTLE_TEXT_ROOM && room >= LITTLE_TEXT_RATIO * characters as f64 {
                reasons.push(Reason::LittleText {
                    characters,
                    room: room.round() as usize,
                });
            }
        }
    }
    for reading in readings {
        if disagrees(reading, line) {
            reasons.push(Reason::EnginesDisagree {
                engine: reading.engine.clone(),
                reading: reading.text.clone(),
            });
        }
    }
    reasons
}

/// The block on the page that holds most of `line`'s box, if one does. Only between blocks of
/// usual size: a sound effect's or the art's box can lie across a bubble and hold its own text.
fn overlaps(line: &ReadLine, page: &[ReadLine]) -> Option<Reason> {
    let area = line.r#box.filter(|_| sized(line.kind))?;
    let own = (area[2] * area[3]) as f64;
    if own <= 0.0 {
        return None;
    }
    page.iter()
        .filter(|other| other.id != line.id && sized(other.kind))
        .filter_map(|other| {
            let outer = other.r#box?;
            let width = (area[0] + area[2]).min(outer[0] + outer[2]) - area[0].max(outer[0]);
            let height = (area[1] + area[3]).min(outer[1] + outer[3]) - area[1].max(outer[1]);
            let share = (width.max(0) * height.max(0)) as f64 / own;
            (share >= OVERLAP_SHARE).then_some((other, share))
        })
        .max_by(|first, second| first.1.total_cmp(&second.1))
        .map(|(other, share)| Reason::Overlaps {
            number: other.number,
            id: other.id,
            share: (share * 100.0).round() / 100.0,
        })
}

/// Whether two readings say the same, ignoring what is only an engine's style: spaces and
/// line breaks, full- or half-width letters and punctuation, how long an ellipsis is and which
/// dots it's written with, how many `!` and `?` there are in a row and in what order, and small
/// vowel kana against full-size ones.
pub fn agrees(first: &str, second: &str) -> bool {
    normalize(first) == normalize(second)
}

fn normalize(text: &str) -> String {
    let mut normal = String::new();
    let mut characters = folded(text).peekable();
    while let Some(character) = characters.next() {
        let run: fn(char) -> bool = match character {
            '…' | '.' | '・' => |next| matches!(next, '…' | '.' | '・'),
            '!' | '?' => |next| matches!(next, '!' | '?'),
            other => {
                normal.push(other);
                continue;
            }
        };
        let mut length = 1;
        while characters.next_if(|next| run(*next)).is_some() {
            length += 1;
        }
        normal.push(match character {
            '!' | '?' => '!',
            // One `.` ends a sentence and one `・` joins a name: only a run of them, or an
            // ellipsis character, is an ellipsis.
            '.' | '・' if length == 1 => character,
            _ => '…',
        });
    }
    normal
}

/// `text` without spaces, each character in the one form [`normalize`] compares.
fn folded(text: &str) -> impl Iterator<Item = char> {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .map(|character| match character {
            // Full-width ASCII to ASCII, the full-width tilde ～ included.
            '\u{FF01}'..='\u{FF5E}' => {
                char::from_u32(character as u32 - 0xFF01 + 0x21).unwrap_or(character)
            }
            '〜' => '~',
            '‥' => '…',
            '･' => '・',
            '‼' | '⁉' | '⁈' => '!',
            // Small vowels only: っ, ゃ, ゅ and ょ change the word.
            'ぁ' => 'あ',
            'ぃ' => 'い',
            'ぅ' => 'う',
            'ぇ' => 'え',
            'ぉ' => 'お',
            'ァ' => 'ア',
            'ィ' => 'イ',
            'ゥ' => 'ウ',
            'ェ' => 'エ',
            'ォ' => 'オ',
            other => other,
        })
}

fn visible(text: &str) -> usize {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .count()
}

/// The types whose characters are about the chapter's usual size: not sound effects, art or
/// background text, which can be any size.
fn sized(kind: &str) -> bool {
    [
        BlockType::Dialogue,
        BlockType::Thought,
        BlockType::Narration,
        BlockType::Offpanel,
    ]
    .iter()
    .any(|block_type| block_type.name() == kind)
}

/// The chapter's usual character size in page pixels: the median, over lines of usual size with two
/// characters or more, of the side of a square that each character would get in its box. None with
/// fewer than [`SIZE_SAMPLE`] such lines.
fn usual_size<'line>(lines: impl Iterator<Item = &'line ReadLine>) -> Option<f64> {
    let mut sizes = lines
        .filter(|line| sized(line.kind))
        .filter_map(|line| {
            let characters = visible(&line.japanese);
            let area = line.r#box?;
            (characters >= 2 && area[2] > 0 && area[3] > 0)
                .then(|| ((area[2] * area[3]) as f64 / characters as f64).sqrt())
        })
        .collect::<Vec<_>>();
    if sizes.len() < SIZE_SAMPLE {
        return None;
    }
    sizes.sort_by(f64::total_cmp);
    Some(sizes[sizes.len() / 2])
}

fn placeholder(text: &str) -> bool {
    let lower = text.to_lowercase();
    text.chars()
        .any(|character| PLACEHOLDER_GLYPHS.contains(&character))
        || PLACEHOLDER_TOKENS.iter().any(|token| lower.contains(token))
}

/// The characters, once each in order of appearance, that Japanese manga text doesn't use.
/// Placeholder glyphs are their own check.
pub fn odd_characters(text: &str) -> String {
    let mut odd = String::new();
    for character in text.chars() {
        if !usual(character) && !PLACEHOLDER_GLYPHS.contains(&character) && !odd.contains(character)
        {
            odd.push(character);
        }
    }
    odd
}

/// Whether a character belongs in Japanese manga text: Japanese letters, ASCII, and the
/// punctuation, marks and symbols lettering uses.
fn usual(character: char) -> bool {
    character.is_whitespace()
        || tags::japanese(character)
        || matches!(character,
            '\u{20}'..='\u{7E}'
            // Latin-1's punctuation and signs, and × ÷.
            | '\u{A0}'..='\u{BF}' | '×' | '÷'
            // General punctuation: dashes, quotes, ‥ … ※ ‼ ⁉.
            | '\u{2010}'..='\u{205E}'
            // Letterlike symbols, number forms, arrows, ∞.
            | '\u{2100}'..='\u{21FF}' | '∞'
            // Enclosed numbers, box drawing (long dashes), shapes, symbols (♡ ☆ ♪) and dingbats.
            | '\u{2460}'..='\u{27BF}'
            // CJK punctuation, kana in full (ー ・ ゝ ゞ), small katakana, enclosed and squared.
            | '\u{3000}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{3200}'..='\u{33FF}'
            // Kanji outside the common block.
            | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3134F}'
            // CJK compatibility forms (vertical punctuation) and full- and half-width forms.
            | '\u{FE30}'..='\u{FE4F}' | '\u{FF00}'..='\u{FFEF}')
}

/// The repeated part of a line that loops: one character [`SINGLE_LOOP`] times or more (outside
/// [`DRAWN_OUT`]), or a run of 2 to [`LONGEST_LOOP`] characters, not itself a repeat,
/// [`CHUNK_LOOP`] times or more.
pub fn repeated(text: &str) -> Option<String> {
    let characters = text
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<Vec<_>>();
    for start in 0..characters.len() {
        let character = characters[start];
        let run = characters[start..]
            .iter()
            .take_while(|other| **other == character)
            .count();
        if run >= SINGLE_LOOP && !DRAWN_OUT.contains(&character) {
            return Some(characters[start..start + run].iter().collect());
        }
        for length in 2..=LONGEST_LOOP {
            let Some(chunk) = characters.get(start..start + length) else {
                break;
            };
            if (1..length).any(|period| length % period == 0 && periodic(chunk, period)) {
                continue;
            }
            let repeats = characters[start..]
                .chunks_exact(length)
                .take_while(|next| *next == chunk)
                .count();
            if repeats >= CHUNK_LOOP {
                return Some(characters[start..start + repeats * length].iter().collect());
            }
        }
    }
    None
}

fn periodic(chunk: &[char], period: usize) -> bool {
    chunk
        .iter()
        .enumerate()
        .all(|(index, character)| *character == chunk[index % period])
}

#[cfg(test)]
mod tests {
    use koharu_scene::EntityId;

    use super::*;

    /// A line whose box is `area` moved right by its number, so the lines of a test page lie apart.
    fn line(number: usize, kind: &'static str, japanese: &str, area: [i64; 4]) -> ReadLine {
        let area = [area[0] + number as i64 * 1000, area[1], area[2], area[3]];
        ReadLine {
            number,
            id: EntityId::new(),
            kind,
            japanese: japanese.to_owned(),
            japanese_by: Some("ocr".to_owned()),
            english: None,
            english_by: None,
            speaker: None,
            spoken_to: Vec::new(),
            talked_about: Vec::new(),
            no_translate: false,
            reviewed: false,
            flags: tags::flags(japanese, None),
            flagged: Vec::new(),
            r#box: Some(area),
        }
    }

    fn page(lines: Vec<ReadLine>) -> ReadPage {
        ReadPage {
            page: EntityId::new(),
            label: "001".to_owned(),
            width: 800.0,
            height: 1200.0,
            lines,
        }
    }

    /// Five ordinary lines, 40 px a character, then `extra`.
    fn chapter(extra: Vec<ReadLine>) -> Vec<ReadPage> {
        let mut lines = (1..=5)
            .map(|number| line(number, "dialogue", "おはようございます", [0, 0, 40, 360]))
            .collect::<Vec<_>>();
        lines.extend(extra);
        vec![page(lines)]
    }

    fn reasons_of(
        pages: &[ReadPage],
        readings: &HashMap<EntityId, Vec<Reading>>,
    ) -> Vec<Vec<Reason>> {
        find(pages, readings, false)
            .into_iter()
            .map(|suspect| suspect.reasons)
            .collect()
    }

    #[test]
    fn ordinary_lines_are_not_suspect() {
        let pages = chapter(vec![
            line(6, "dialogue", "えっ!? 本当…？", [0, 0, 40, 280]),
            line(7, "narration", "──そして、三年後。", [0, 0, 40, 360]),
            line(8, "dialogue", "ハハハハハハハハ", [0, 0, 40, 320]),
            line(9, "sfx", "ゴゴゴゴゴゴゴゴゴゴゴゴ", [0, 0, 300, 900]),
            line(10, "dialogue", "♡ ①② ※ ～ ＯＫ だよ", [0, 0, 40, 400]),
            line(11, "not_text", "", [0, 0, 300, 300]),
        ]);
        assert!(find(&pages, &HashMap::new(), false).is_empty());
    }

    #[test]
    fn empty_placeholder_and_odd_text_is_suspect() {
        let pages = chapter(vec![
            line(6, "dialogue", "  ", [0, 0, 40, 80]),
            line(7, "dialogue", "待って□ください", [0, 0, 40, 320]),
            line(8, "dialogue", "<unk>です", [0, 0, 40, 240]),
            line(9, "dialogue", "안녕ですé", [0, 0, 40, 200]),
        ]);
        assert_eq!(
            reasons_of(&pages, &HashMap::new()),
            [
                vec![Reason::Empty],
                vec![Reason::Placeholder],
                vec![Reason::Placeholder],
                vec![Reason::OddCharacters {
                    characters: "안녕é".to_owned()
                }],
            ]
        );
    }

    #[test]
    fn a_models_loop_is_suspect_but_drawn_out_sounds_are_not() {
        assert_eq!(
            repeated("ですですですですね").as_deref(),
            Some("ですですですです")
        );
        assert_eq!(
            repeated("ああああああああああ").as_deref(),
            Some("ああああああああああ")
        );
        assert_eq!(repeated("ですですですね"), None);
        assert_eq!(repeated("ハハハハハハハハ"), None);
        assert_eq!(repeated("えーーーーーーーーーーー"), None);
        assert_eq!(repeated("……………………"), None);
    }

    #[test]
    fn little_text_for_a_big_box_is_suspect() {
        // Room for 300×400 / 40² = 75 characters, with 2.
        let pages = chapter(vec![line(6, "dialogue", "はい", [0, 0, 300, 400])]);
        assert_eq!(
            reasons_of(&pages, &HashMap::new()),
            [vec![Reason::LittleText {
                characters: 2,
                room: 75
            }]]
        );
        // Too few lines to know the chapter's usual size.
        let few = vec![page(vec![line(1, "dialogue", "はい", [0, 0, 300, 400])])];
        assert!(find(&few, &HashMap::new(), false).is_empty());
    }

    #[test]
    fn koharus_doubts_count_unless_the_user_answered_them() {
        let mut english = line(6, "dialogue", "OK", [0, 0, 40, 80]);
        let mut answered = english.clone();
        answered.number = 7;
        answered.no_translate = true;
        let mut art = line(8, "not_text", "12", [0, 0, 40, 80]);
        art.flags.push(Flag::LowScore);
        english.flags.push(Flag::LowScore);
        let pages = chapter(vec![english, answered, art]);
        assert_eq!(
            reasons_of(&pages, &HashMap::new()),
            [vec![Reason::NoJapanese, Reason::LowScore]]
        );
    }

    #[test]
    fn a_second_reading_that_differs_is_suspect() {
        let pages = chapter(vec![
            line(6, "dialogue", "魔法のヒール", [0, 0, 40, 200]),
            line(7, "dialogue", "ありがとう...", [0, 0, 40, 280]),
        ]);
        let reading = |text: &str| {
            vec![Reading {
                engine: "manga-ocr".to_owned(),
                text: text.to_owned(),
                settled: false,
            }]
        };
        let readings = HashMap::from([
            (pages[0].lines[5].id, reading("魔法の バブ")),
            (pages[0].lines[6].id, reading("ありがとう…")),
        ]);
        let suspects = find(&pages, &readings, false);
        assert_eq!(suspects.len(), 1);
        assert_eq!(suspects[0].number, 6);
        assert_eq!(
            suspects[0].reasons,
            [Reason::EnginesDisagree {
                engine: "manga-ocr".to_owned(),
                reading: "魔法の バブ".to_owned()
            }]
        );
        assert!(agrees("ＯＫ！ 待って", "OK!待って"));

        // Settled by the agent: listed still, a disagreement no more.
        let mut settled = readings.clone();
        settled.get_mut(&pages[0].lines[5].id).unwrap()[0].settled = true;
        assert!(find(&pages, &settled, false).is_empty());
    }

    #[test]
    fn an_engines_style_is_not_a_disagreement() {
        // Ellipses of any length and dot.
        assert!(agrees("まさか……", "まさか…"));
        assert!(agrees("まさか・・", "まさか‥‥‥"));
        assert!(agrees("えっ......", "えっ…"));
        // How many marks, and which.
        assert!(agrees("なに!?", "なに！"));
        assert!(agrees("なに⁉", "なに？！"));
        // Small vowel kana.
        assert!(agrees("あぁぁ", "あああ"));
        assert!(agrees("ウォー", "ウオー"));

        // What changes the word still disagrees.
        assert!(!agrees("きって", "きつて"));
        assert!(!agrees("しょう", "しよう"));
        assert!(!agrees("ヒール", "ビール"));
        assert!(!agrees("ジョン・スミス", "ジョンスミス"));
        assert!(!agrees("そうか。", "そうか…"));
        assert!(!agrees("なに!", "なに"));
    }

    #[test]
    fn detects_low_score_is_answered_by_rewriting_the_japanese() {
        let mut ocr = line(6, "dialogue", "はい", [0, 0, 40, 80]);
        ocr.flags.push(Flag::LowScore);
        let mut fixed = line(7, "dialogue", "はい", [0, 0, 40, 80]);
        fixed.flags.push(Flag::LowScore);
        fixed.japanese_by = Some("agent".to_owned());
        let pages = chapter(vec![ocr, fixed]);
        let suspects = find(&pages, &HashMap::new(), false);
        assert_eq!(suspects.len(), 1);
        assert_eq!(suspects[0].number, 6);
    }

    #[test]
    fn a_box_mostly_inside_another_is_suspect() {
        let at = |number, kind, japanese, area: [i64; 4]| {
            let mut placed = line(number, kind, japanese, area);
            placed.r#box = Some(area);
            placed
        };
        let whole = at(6, "dialogue", "おはようございます", [100, 500, 80, 360]);
        let whole_id = whole.id;
        let pages = chapter(vec![
            whole,
            // A piece of the same bubble: all of it inside.
            at(7, "dialogue", "おはよう", [100, 500, 40, 160]),
            // A neighbour that only touches it: a tenth inside.
            at(8, "dialogue", "ございます", [172, 500, 80, 360]),
            // A sound effect across the bubble isn't a piece of it.
            at(9, "sfx", "ドン", [110, 510, 40, 80]),
        ]);
        let suspects = find(&pages, &HashMap::new(), false);
        assert_eq!(suspects.len(), 1);
        assert_eq!(suspects[0].number, 7);
        assert_eq!(
            suspects[0].reasons,
            [Reason::Overlaps {
                number: 6,
                id: whole_id,
                share: 1.0
            }]
        );
    }

    #[test]
    fn reviewed_lines_are_left_out_unless_asked_for() {
        let mut empty = line(6, "dialogue", "", [0, 0, 40, 80]);
        empty.reviewed = true;
        let pages = chapter(vec![empty]);
        assert!(find(&pages, &HashMap::new(), false).is_empty());
        assert_eq!(find(&pages, &HashMap::new(), true).len(), 1);
    }
}
