//! The scan for names not in the glossary yet: words in a chapter's Japanese
//! that look like a name or a term but match no entry in Characters & Terms, so Send would guess
//! their English afresh in every chapter. Free, and it changes nothing Send sends.
//!
//! Two signs, as the prototype had none: a word just before an honorific, and a katakana word on
//! several lines. Speaker tags aren't a sign here, since they can only name the series'
//! characters. Blocks Send doesn't translate, and `sfx` blocks, are skipped: their katakana is
//! sound, not names. A word the user marked *Not a name* is the series' (`Series::not_names`), so
//! it stays out of every chapter's scan.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use specta::Type;

use crate::{send::ChapterBlock, series::Series, tags::BlockType};

/// The honorifics a name comes before, longest first so `ちゃん` isn't read as a shorter one.
const HONORIFICS: [&str; 6] = ["ちゃん", "さん", "さま", "くん", "様", "殿"];

/// Words of two kanji or more before an honorific that are kin, a role or a stock phrase rather
/// than a name: 叔母さん, 旦那様, ご苦労さま, 皆々様. A single kanji (母さん, 皆さん, 貴様) is
/// never taken as a name.
const NOT_NAMES: [&str; 17] = [
    "叔父", "叔母", "伯父", "伯母", "祖父", "祖母", "旦那", "皆々", "苦労", "世話", "馳走", "得意",
    "貴方", "貴女", "何方", "殿方", "奥方",
];

/// Everyday katakana words that are never taken as a name: loanwords, slang and interjections.
/// Built in, so the user doesn't mark each one *Not a name* in every series; a series' own
/// `not_names` stays the user's answer and isn't filled from it.
const LOANWORDS: &str = include_str!("loanwords.txt");

/// The built-in list's words: its lines but the blank ones and `#` comments.
fn loanwords() -> impl Iterator<Item = &'static str> {
    LOANWORDS
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

/// Whether `word` is on the built-in list, as a whole word.
fn loanword(word: &str) -> bool {
    loanwords().any(|line| line == word)
}

/// The most words listed, so a chapter full of loanwords doesn't bury the names.
const MOST: usize = 30;

/// A word that looks like a name or a term and matches no glossary entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct Unlisted {
    pub japanese: String,
    /// The lines it's on.
    #[specta(type = f64)]
    pub lines: usize,
    /// The honorific it came before on some line, when that's why it's listed.
    pub honorific: Option<String>,
}

fn katakana(character: char) -> bool {
    matches!(character, '\u{30A1}'..='\u{30FA}' | 'ー' | '・')
}

fn kanji(character: char) -> bool {
    matches!(character, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '々')
}

/// The run of katakana, or of kanji, that ends where `end` starts, in `text`. A `・` only joins
/// katakana, as in a full name. A single kanji is left out: before an honorific it's a verb's stem
/// (行くんだ) or a word like 同様 far more often than a name.
fn word_before(text: &str, end: usize) -> Option<&str> {
    let before = &text[..end];
    let last = before.chars().next_back()?;
    let kind: fn(char) -> bool = if katakana(last) && last != '・' {
        katakana
    } else if kanji(last) {
        kanji
    } else {
        return None;
    };
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, character)| kind(*character))
        .last()
        .map(|(index, _)| index)?;
    let word = before[start..].trim_start_matches('・');
    (katakana(last) || word.chars().count() >= 2).then_some(word)
}

/// Each run of katakana in `text` of two letters or more, `ー` and `・` not counted.
fn katakana_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !katakana(character))
        .map(|word| word.trim_matches('・'))
        .filter(|word| word.chars().filter(|c| !matches!(c, 'ー' | '・')).count() >= 2)
}

/// A sound rather than a name: one sound twice, as ドキドキ, or a word cut off by a small ッ, as a
/// laugh (ヒヒッ) or a shout is.
fn sound(word: &str) -> bool {
    word.ends_with('ッ') || doubled(word)
}

/// A word made of one sound twice, as ドキドキ or ゴゴ: an SFX in a bubble, not a name.
fn doubled(word: &str) -> bool {
    let characters = word.chars().collect::<Vec<_>>();
    let half = characters.len() / 2;
    characters.len() % 2 == 0 && characters[..half] == characters[half..]
}

/// Whether `word` is in the glossary: one of an entry's Japanese forms (or a character's reading)
/// holds it, or it holds one, so トモ and トモ・スミス are the same name.
fn listed(series: &Series, word: &str) -> bool {
    let forms = series
        .characters
        .iter()
        .flat_map(|character| character.names_ja.iter().chain(&character.reading))
        .chain(series.terms.iter().flat_map(|term| &term.source_ja))
        .map(|form| form.trim())
        .filter(|form| !form.is_empty());
    forms
        .into_iter()
        .any(|form| form.contains(word) || word.contains(form))
}

/// The chapter's words that look like names or terms and aren't in `series`' glossary, on the
/// most lines first.
pub fn unlisted(series: &Series, blocks: &[ChapterBlock]) -> Vec<Unlisted> {
    unlisted_on(series, blocks)
        .into_iter()
        .map(|(word, _)| word)
        .collect()
}

/// [`unlisted`], each word with the blocks it's on, as places in `blocks`: what an agent needs to
/// find the word the window's warning means.
pub fn unlisted_on(series: &Series, blocks: &[ChapterBlock]) -> Vec<(Unlisted, Vec<usize>)> {
    // Word to the lines it's on, and the honorific it came before.
    let mut found: BTreeMap<&str, (BTreeSet<usize>, Option<&'static str>)> = BTreeMap::new();
    let lines = blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| block.sent() && block.tags.block_type != BlockType::Sfx);
    for (line, block) in lines {
        let text = block.source.as_str();
        for honorific in HONORIFICS {
            for (at, _) in text.match_indices(honorific) {
                let Some(word) = word_before(text, at) else {
                    continue;
                };
                if NOT_NAMES.contains(&word) {
                    continue;
                }
                let entry = found.entry(word).or_default();
                entry.0.insert(line);
                entry.1.get_or_insert(honorific);
            }
        }
        for word in katakana_words(text) {
            if !sound(word) {
                found.entry(word).or_default().0.insert(line);
            }
        }
    }
    let mut unlisted = found
        .into_iter()
        // A katakana word on one line only is as likely a loanword as a name.
        .filter(|(_, (lines, honorific))| honorific.is_some() || lines.len() >= 2)
        // The built-in list only narrows this scan: a glossary entry for a word on it (a
        // character called ネコ) is matched as ever wherever the glossary is used.
        .filter(|(word, _)| {
            !listed(series, word)
                && !loanword(word)
                && !series.not_names.iter().any(|not| not == word)
        })
        .map(|(word, (lines, honorific))| {
            (
                Unlisted {
                    japanese: word.to_owned(),
                    lines: lines.len(),
                    honorific: honorific.map(str::to_owned),
                },
                lines.into_iter().collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    unlisted.sort_by(|(a, _), (b, _)| {
        b.lines
            .cmp(&a.lines)
            .then_with(|| a.japanese.cmp(&b.japanese))
    });
    unlisted.truncate(MOST);
    unlisted
}

#[cfg(test)]
mod tests {
    use koharu_scene::EntityId;

    use super::*;
    use crate::{
        series::{Character, Gender},
        tags::Tags,
    };

    fn series() -> Series {
        let mut series = Series::new("test", None);
        series.characters.push(Character {
            id: "tomo".into(),
            names_ja: vec!["トモ・スミス".into()],
            reading: None,
            gender: Gender::Male,
            english: Some("Tomo".into()),
            note: None,
            always_send: false,
        });
        series
    }

    fn block(source: &str, block_type: BlockType) -> ChapterBlock {
        let mut tags = Tags::guess(Some("dev.koharu.text.dialogue"));
        tags.block_type = block_type;
        ChapterBlock {
            layer: EntityId::new(),
            content: EntityId::new(),
            page: 1,
            source: source.to_owned(),
            held: None,
            tags,
        }
    }

    fn words(blocks: &[ChapterBlock]) -> Vec<(String, usize, Option<String>)> {
        unlisted(&series(), blocks)
            .into_iter()
            .map(|word| (word.japanese, word.lines, word.honorific))
            .collect()
    }

    #[test]
    fn a_word_before_an_honorific_is_listed_from_one_line() {
        let blocks = [block("ハイデマリーさん、行くよ！", BlockType::Dialogue)];
        assert_eq!(
            words(&blocks),
            [("ハイデマリー".into(), 1, Some("さん".into()))]
        );
    }

    #[test]
    fn a_stock_phrase_before_an_honorific_is_not_a_name() {
        let blocks = [
            block("ご苦労さまです", BlockType::Dialogue),
            block("皆々様、お世話さまでした", BlockType::Dialogue),
        ];
        assert_eq!(words(&blocks), []);
    }

    #[test]
    fn each_word_comes_with_the_blocks_it_is_on() {
        let blocks = [
            block("おはよう", BlockType::Dialogue),
            block("ねえ、田中くん", BlockType::Dialogue),
            block("田中くんは？", BlockType::Dialogue),
        ];
        let found = unlisted_on(&series(), &blocks);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0.japanese, "田中");
        assert_eq!(found[0].1, [1, 2]);
    }

    #[test]
    fn a_kanji_name_before_an_honorific_is_listed() {
        let blocks = [block("ねえ、田中くん", BlockType::Dialogue)];
        assert_eq!(words(&blocks), [("田中".into(), 1, Some("くん".into()))]);
    }

    #[test]
    fn a_single_kanji_before_an_honorific_is_not_a_name() {
        let blocks = [block("行くんだ！同様に模様も", BlockType::Dialogue)];
        assert!(words(&blocks).is_empty());
    }

    #[test]
    fn kin_and_pronouns_before_an_honorific_are_not_names() {
        let blocks = [block(
            "母さん！皆さん、貴様！お客様、叔母さん、旦那様",
            BlockType::Dialogue,
        )];
        assert!(words(&blocks).is_empty());
    }

    #[test]
    fn a_katakana_word_needs_two_lines() {
        let once = [block("ラビリンスだ", BlockType::Dialogue)];
        assert!(words(&once).is_empty());
        let twice = [
            block("ラビリンスだ", BlockType::Dialogue),
            block("あのラビリンスに", BlockType::Narration),
        ];
        assert_eq!(words(&twice), [("ラビリンス".into(), 2, None)]);
    }

    #[test]
    fn glossary_names_and_their_parts_are_left_out() {
        let blocks = [
            block("トモさん", BlockType::Dialogue),
            block("トモ・スミスだ", BlockType::Dialogue),
            block("スミスか", BlockType::Dialogue),
        ];
        assert!(words(&blocks).is_empty());
    }

    #[test]
    fn sfx_blocks_and_doubled_sounds_are_skipped() {
        let blocks = [
            block("ゴゴゴゴ", BlockType::Sfx),
            block("ゴゴゴゴ", BlockType::Sfx),
            block("ドキドキする", BlockType::Dialogue),
            block("ドキドキだ", BlockType::Dialogue),
            block("ヒヒッ", BlockType::Dialogue),
            block("ヒヒッ！", BlockType::Dialogue),
        ];
        assert!(words(&blocks).is_empty());
    }

    #[test]
    fn a_word_marked_not_a_name_stays_out() {
        let mut series = series();
        series.not_names.push("ハイデマリー".into());
        let blocks = [block("ハイデマリーさん、田中くん", BlockType::Dialogue)];
        let words = unlisted(&series, &blocks)
            .into_iter()
            .map(|word| word.japanese)
            .collect::<Vec<_>>();
        assert_eq!(words, ["田中"]);
    }

    #[test]
    fn everyday_loanwords_and_slang_are_left_out() {
        let blocks = [
            block("マジでヤバいって！ゲームしよう", BlockType::Dialogue),
            block("マジか…ゲームならアルマも", BlockType::Dialogue),
            block("メイドさん、ラーメンちょうだい", BlockType::Dialogue),
            block("アルマのラーメン？", BlockType::Narration),
        ];
        assert_eq!(words(&blocks), [("アルマ".into(), 2, None)]);
    }

    #[test]
    fn a_loanword_only_matches_whole() {
        let blocks = [
            block("ドラゴンキングだ", BlockType::Dialogue),
            block("ドラゴンキングめ", BlockType::Dialogue),
        ];
        assert_eq!(words(&blocks), [("ドラゴンキング".into(), 2, None)]);
    }

    #[test]
    fn the_list_has_no_word_the_scan_could_never_match() {
        for word in loanwords() {
            assert_eq!(katakana_words(word).collect::<Vec<_>>(), [word], "{word}");
            assert!(!sound(word), "{word}");
        }
    }

    #[test]
    fn the_list_has_no_word_twice() {
        let mut seen = std::collections::HashSet::new();
        for word in loanwords() {
            assert!(seen.insert(word), "{word} is listed twice");
        }
    }

    #[test]
    fn the_most_lines_come_first() {
        let blocks = [
            block("アルマとベルタ", BlockType::Dialogue),
            block("アルマとベルタ", BlockType::Dialogue),
            block("アルマ", BlockType::Dialogue),
        ];
        assert_eq!(
            words(&blocks),
            [("アルマ".into(), 3, None), ("ベルタ".into(), 2, None)]
        );
    }
}
