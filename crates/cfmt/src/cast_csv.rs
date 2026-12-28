//! Characters & Terms as a CSV file, for bulk edits in a spreadsheet and for copying a
//! glossary to another series. One row per entry, characters first, with a `kind` column. A list
//! (`names_ja`, `source_ja`) is one cell, split with `;`. The file starts with a UTF-8 byte order
//! mark, so a spreadsheet reads the Japanese as UTF-8.
//!
//! An import matches rows to entries by ID and changes nothing until it's saved: [`import`] gives
//! the merged characters and terms and every change, for the preview. An entry the file doesn't
//! have stays as it is, and a column the file doesn't have keeps each entry's value, so a file
//! with only `kind`, `id` and `english` changes only the English.

use anyhow::{Context as _, Result, bail, ensure};
use serde::Serialize;
use specta::Type;

use crate::series::{Category, Character, Gender, Series, Term};

const BOM: char = '\u{feff}';
const COLUMNS: [&str; 9] = [
    "kind",
    "id",
    "japanese",
    "reading",
    "gender",
    "english",
    "note",
    "always_send",
    "category",
];
const LIST: char = ';';

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Character,
    Term,
}

/// One difference an import makes, as the preview lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct CastChange {
    pub kind: EntryKind,
    pub id: String,
    /// The column that changes, or None for a new entry.
    pub field: Option<String>,
    pub before: String,
    pub after: String,
}

/// What an import would save: the whole of each list, and what differs from now.
#[derive(Clone, Debug, Serialize, Type)]
pub struct CastImport {
    pub characters: Vec<Character>,
    pub terms: Vec<Term>,
    pub changes: Vec<CastChange>,
}

fn category_name(category: Category) -> &'static str {
    match category {
        Category::SkillOrSpell => "skill or spell",
        Category::Place => "place",
        Category::Item => "item",
        Category::TitleOrRank => "title or rank",
        Category::Organization => "organization",
        Category::Other => "other",
    }
}

fn gender_name(gender: Gender) -> &'static str {
    match gender {
        Gender::Male => "male",
        Gender::Female => "female",
        Gender::Nonbinary => "nonbinary",
        Gender::Unknown => "unknown",
    }
}

/// The cells of one entry, by [`COLUMNS`].
fn character_cells(character: &Character) -> [String; 9] {
    [
        "character".into(),
        character.id.clone(),
        character.names_ja.join(&format!("{LIST} ")),
        character.reading.clone().unwrap_or_default(),
        gender_name(character.gender).into(),
        character.english.clone().unwrap_or_default(),
        character.note.clone().unwrap_or_default(),
        yes(character.always_send),
        String::new(),
    ]
}

fn term_cells(term: &Term) -> [String; 9] {
    [
        "term".into(),
        term.id.clone(),
        term.source_ja.join(&format!("{LIST} ")),
        String::new(),
        String::new(),
        term.english.clone().unwrap_or_default(),
        term.note.clone().unwrap_or_default(),
        yes(term.always_send),
        term.category.map(category_name).unwrap_or_default().into(),
    ]
}

fn yes(value: bool) -> String {
    if value { "yes" } else { "no" }.into()
}

/// The series' Characters & Terms as CSV.
pub fn export(series: &Series) -> String {
    let mut out = String::from(BOM);
    let mut row = |cells: &[String]| {
        let cells = cells.iter().map(|cell| quote(cell)).collect::<Vec<_>>();
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    };
    row(&COLUMNS.map(str::to_owned));
    for character in &series.characters {
        row(&character_cells(character));
    }
    for term in &series.terms {
        row(&term_cells(term));
    }
    out
}

fn quote(cell: &str) -> String {
    if cell.contains([',', '"', '\n', '\r']) || cell.trim() != cell {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_owned()
    }
}

/// The rows of a CSV file: fields split on commas, a quoted field may hold commas, quotes (doubled)
/// and line breaks. Rows with no text at all are skipped.
fn parse(text: &str) -> Result<Vec<Vec<String>>> {
    let text = text.strip_prefix(BOM).unwrap_or(text);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                c => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c => field.push(c),
        }
    }
    ensure!(!quoted, "a quoted cell is never closed");
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|row| row.iter().any(|cell| !cell.trim().is_empty()));
    Ok(rows)
}

fn optional(cell: &str) -> Option<String> {
    let cell = cell.trim();
    (!cell.is_empty()).then(|| cell.to_owned())
}

fn list(cell: &str) -> Vec<String> {
    cell.split(LIST)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn flag(cell: &str) -> Result<bool> {
    Ok(match cell.trim().to_lowercase().as_str() {
        "yes" | "true" | "1" | "y" | "x" => true,
        "no" | "false" | "0" | "n" | "" => false,
        other => bail!("{other:?} isn't yes or no"),
    })
}

fn gender(cell: &str) -> Result<Gender> {
    let name = cell.trim().to_lowercase();
    if name.is_empty() {
        return Ok(Gender::Unknown);
    }
    [
        Gender::Male,
        Gender::Female,
        Gender::Nonbinary,
        Gender::Unknown,
    ]
    .into_iter()
    .find(|gender| gender_name(*gender) == name)
    .with_context(|| format!("{name:?} isn't male, female, nonbinary or unknown"))
}

fn category(cell: &str) -> Result<Option<Category>> {
    let name = cell.trim().to_lowercase().replace(['_', '-'], " ");
    if name.is_empty() {
        return Ok(None);
    }
    [
        Category::SkillOrSpell,
        Category::Place,
        Category::Item,
        Category::TitleOrRank,
        Category::Organization,
        Category::Other,
    ]
    .into_iter()
    .find(|category| category_name(*category) == name)
    .map(Some)
    .with_context(|| {
        format!(
            "{name:?} isn't a category: skill or spell, place, item, title or rank, organization or other"
        )
    })
}

/// Reads `text` against `series`: the lists an import saves, and what it changes.
pub fn import(series: &Series, text: &str) -> Result<CastImport> {
    let mut rows = parse(text)?.into_iter();
    let header = rows.next().context("the file is empty")?;
    let mut columns = Vec::new();
    for name in &header {
        let name = name.trim().to_lowercase();
        let index = COLUMNS
            .iter()
            .position(|column| *column == name)
            .with_context(|| format!("{name:?} isn't a column: {}", COLUMNS.join(", ")))?;
        ensure!(
            !columns.contains(&index),
            "the column {name:?} is there twice"
        );
        columns.push(index);
    }
    for needed in ["kind", "id"] {
        ensure!(
            header
                .iter()
                .any(|name| name.trim().eq_ignore_ascii_case(needed)),
            "the file has no {needed:?} column"
        );
    }

    let mut characters = series.characters.clone();
    let mut terms = series.terms.clone();
    let mut seen = Vec::<String>::new();
    for (number, cells) in (2..).zip(rows) {
        let read = |row: &[String]| -> Result<[Option<String>; 9]> {
            ensure!(
                row.len() <= columns.len(),
                "it has more cells than the header"
            );
            let mut out: [Option<String>; 9] = Default::default();
            for (cell, column) in row.iter().zip(&columns) {
                out[*column] = Some(cell.clone());
            }
            Ok(out)
        };
        let row = (|| -> Result<()> {
            let cells = read(&cells)?;
            let cell = |column: usize| cells[column].as_deref();
            let id = cell(1).map(str::trim).unwrap_or_default().to_owned();
            ensure!(!id.is_empty(), "it has no ID");
            ensure!(!seen.contains(&id), "{id:?} is in the file twice");
            seen.push(id.clone());
            match cell(0).unwrap_or_default().trim().to_lowercase().as_str() {
                "character" => {
                    ensure!(
                        !terms.iter().any(|term| term.id == id),
                        "{id:?} is a term, not a character"
                    );
                    let index = match characters.iter().position(|entry| entry.id == id) {
                        Some(index) => index,
                        None => {
                            characters.push(Character {
                                id: id.clone(),
                                names_ja: Vec::new(),
                                reading: None,
                                gender: Gender::Unknown,
                                english: None,
                                note: None,
                                always_send: false,
                            });
                            characters.len() - 1
                        }
                    };
                    let entry = &mut characters[index];
                    if let Some(value) = cell(2) {
                        entry.names_ja = list(value);
                    }
                    if let Some(value) = cell(3) {
                        entry.reading = optional(value);
                    }
                    if let Some(value) = cell(4) {
                        entry.gender = gender(value)?;
                    }
                    if let Some(value) = cell(5) {
                        entry.english = optional(value);
                    }
                    if let Some(value) = cell(6) {
                        entry.note = optional(value);
                    }
                    if let Some(value) = cell(7) {
                        entry.always_send = flag(value)?;
                    }
                    if let Some(value) = cell(8) {
                        ensure!(value.trim().is_empty(), "a character has no category");
                    }
                }
                "term" => {
                    ensure!(
                        !characters.iter().any(|character| character.id == id),
                        "{id:?} is a character, not a term"
                    );
                    let index = match terms.iter().position(|entry| entry.id == id) {
                        Some(index) => index,
                        None => {
                            terms.push(Term {
                                id: id.clone(),
                                source_ja: Vec::new(),
                                english: None,
                                note: None,
                                always_send: false,
                                category: None,
                            });
                            terms.len() - 1
                        }
                    };
                    let entry = &mut terms[index];
                    if let Some(value) = cell(2) {
                        entry.source_ja = list(value);
                    }
                    for (column, what) in [(3, "reading"), (4, "gender")] {
                        if let Some(value) = cell(column) {
                            ensure!(value.trim().is_empty(), "a term has no {what}");
                        }
                    }
                    if let Some(value) = cell(5) {
                        entry.english = optional(value);
                    }
                    if let Some(value) = cell(6) {
                        entry.note = optional(value);
                    }
                    if let Some(value) = cell(7) {
                        entry.always_send = flag(value)?;
                    }
                    if let Some(value) = cell(8) {
                        entry.category = category(value)?;
                    }
                }
                other => bail!("its kind is {other:?}, not character or term"),
            }
            Ok(())
        })();
        row.with_context(|| format!("row {number}"))?;
    }

    let mut merged = series.clone();
    merged.characters = characters;
    merged.terms = terms;
    merged.validate()?;
    let changes = changes(series, &merged);
    Ok(CastImport {
        characters: merged.characters,
        terms: merged.terms,
        changes,
    })
}

/// Every difference `after`'s characters and terms make to `before`'s, characters first. An entry
/// `after` no longer has isn't listed: nothing that asks takes entries out.
pub fn changes(before: &Series, after: &Series) -> Vec<CastChange> {
    let mut changes = Vec::new();
    let mut compare = |kind, id: &str, before: Option<[String; 9]>, after: [String; 9]| {
        let Some(before) = before else {
            changes.push(CastChange {
                kind,
                id: id.to_owned(),
                field: None,
                before: String::new(),
                after: [&after[2], &after[5]]
                    .into_iter()
                    .filter(|cell| !cell.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" · "),
            });
            return;
        };
        for column in 2..COLUMNS.len() {
            if before[column] != after[column] {
                changes.push(CastChange {
                    kind,
                    id: id.to_owned(),
                    field: Some(COLUMNS[column].to_owned()),
                    before: before[column].clone(),
                    after: after[column].clone(),
                });
            }
        }
    };
    for character in &after.characters {
        let before = before
            .characters
            .iter()
            .find(|entry| entry.id == character.id)
            .map(character_cells);
        compare(
            EntryKind::Character,
            &character.id,
            before,
            character_cells(character),
        );
    }
    for term in &after.terms {
        let before = before
            .terms
            .iter()
            .find(|entry| entry.id == term.id)
            .map(term_cells);
        compare(EntryKind::Term, &term.id, before, term_cells(term));
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series() -> Series {
        let mut series = Series::new("test", None);
        series.characters.push(Character {
            id: "tomo".into(),
            names_ja: vec!["トモ".into(), "トモ・スミス".into()],
            reading: None,
            gender: Gender::Male,
            english: Some("Tomo".into()),
            note: Some("says \"yo\", often".into()),
            always_send: true,
        });
        series.terms.push(Term {
            id: "heal".into(),
            source_ja: vec!["ヒール".into()],
            english: Some("heal".into()),
            note: None,
            always_send: false,
            category: Some(Category::SkillOrSpell),
        });
        series
    }

    #[test]
    fn an_export_reads_back_with_no_change() {
        let series = series();
        let text = export(&series);
        assert!(text.starts_with(BOM));
        assert!(text.contains("トモ; トモ・スミス"));
        assert!(text.contains("skill or spell"));
        let read = import(&series, &text).unwrap();
        assert!(read.changes.is_empty(), "{:?}", read.changes);
        assert_eq!(read.characters, series.characters);
        assert_eq!(read.terms, series.terms);
    }

    #[test]
    fn an_edit_lists_exactly_what_it_changes() {
        let series = series();
        let text = export(&series).replace(",heal,,no,", ",heal spell,,no,");
        let read = import(&series, &text).unwrap();
        assert_eq!(
            read.changes,
            [CastChange {
                kind: EntryKind::Term,
                id: "heal".into(),
                field: Some("english".into()),
                before: "heal".into(),
                after: "heal spell".into(),
            }]
        );
        assert_eq!(read.terms[0].english.as_deref(), Some("heal spell"));
    }

    #[test]
    fn a_partial_file_adds_and_keeps_the_rest() {
        let series = series();
        let text = "kind,id,english\nterm,guild,the Guild\ncharacter,tomo,Robert\n";
        let read = import(&series, text).unwrap();
        assert_eq!(read.characters[0].english.as_deref(), Some("Robert"));
        assert_eq!(read.characters[0].names_ja.len(), 2, "no japanese column");
        assert_eq!(read.terms.len(), 2);
        assert_eq!(read.changes.len(), 2);
        assert_eq!(read.changes[1].field, None, "guild is new");
    }

    #[test]
    fn bad_rows_say_where() {
        let series = series();
        for (text, wanted) in [
            ("kind,id\nterm,tomo\n", "row 2"),
            ("kind,id\nmonster,x\n", "row 2"),
            ("kind,id,category\nterm,a,spell\n", "row 2"),
            ("kind,colour\n", "colour"),
            ("kind,id\nterm,a\nterm,a\n", "row 3"),
        ] {
            let error = format!("{:#}", import(&series, text).unwrap_err());
            assert!(error.contains(wanted), "{text}: {error}");
        }
    }
}
