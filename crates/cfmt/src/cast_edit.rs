//! Characters & Terms as an agent edits them over MCP: entries by ID, each with only the fields
//! to set. An ID the series has is changed and keeps what isn't given, and a new one is added. An
//! entry that breaks a rule is refused with the reason and the rest still goes in, so one bad ID
//! among dozens doesn't send them all again.
//!
//! Nothing here deletes or renames an entry: speaker tags hold the IDs.

use anyhow::{Result, ensure};
use serde::Serialize;

use crate::{
    cast_csv::{self, CastChange},
    series::{Category, Character, Gender, RESERVED_IDS, Series, Term},
};

/// A character's fields to set. One left out stays as it is, and an empty text or list clears it.
#[derive(Clone, Debug, Default)]
pub struct CharacterEdit {
    pub id: String,
    pub japanese: Option<Vec<String>>,
    pub reading: Option<String>,
    pub gender: Option<Gender>,
    pub english: Option<String>,
    pub note: Option<String>,
    pub always_send: Option<bool>,
}

/// A term's fields to set, as [`CharacterEdit`]'s.
#[derive(Clone, Debug, Default)]
pub struct TermEdit {
    pub id: String,
    pub japanese: Option<Vec<String>>,
    pub category: Option<Category>,
    pub english: Option<String>,
    pub note: Option<String>,
    pub always_send: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Refused {
    pub id: String,
    pub why: String,
}

/// The series with the edits in, not saved yet.
#[derive(Clone, Debug)]
pub struct Applied {
    pub series: Series,
    pub changes: Vec<CastChange>,
    pub refused: Vec<Refused>,
}

pub fn apply(series: &Series, characters: Vec<CharacterEdit>, terms: Vec<TermEdit>) -> Applied {
    let mut merged = series.clone();
    let mut refused = Vec::new();
    let mut given = Vec::new();
    for edit in characters {
        let id = edit.id.trim().to_owned();
        if let Err(error) =
            check(&mut given, &id).and_then(|()| set_character(&mut merged, &id, edit))
        {
            refused.push(Refused {
                id,
                why: error.to_string(),
            });
        }
    }
    for edit in terms {
        let id = edit.id.trim().to_owned();
        if let Err(error) = check(&mut given, &id).and_then(|()| set_term(&mut merged, &id, edit)) {
            refused.push(Refused {
                id,
                why: error.to_string(),
            });
        }
    }
    Applied {
        changes: cast_csv::changes(series, &merged),
        series: merged,
        refused,
    }
}

fn check(given: &mut Vec<String>, id: &str) -> Result<()> {
    ensure!(!id.is_empty(), "it has no ID");
    ensure!(
        !RESERVED_IDS.contains(&id),
        "the ID is reserved for speakers"
    );
    ensure!(
        !given.iter().any(|other| other == id),
        "the ID is in this call twice: only the first counted"
    );
    given.push(id.to_owned());
    Ok(())
}

fn set_character(series: &mut Series, id: &str, edit: CharacterEdit) -> Result<()> {
    ensure!(
        !series.terms.iter().any(|term| term.id == id),
        "the series has it as a term, not a character"
    );
    let japanese = edit.japanese.map(names);
    let index = match series.characters.iter().position(|entry| entry.id == id) {
        Some(index) => index,
        None => {
            has_japanese(japanese.as_deref())?;
            series.characters.push(Character {
                id: id.to_owned(),
                names_ja: Vec::new(),
                reading: None,
                gender: Gender::Unknown,
                english: None,
                note: None,
                always_send: false,
            });
            series.characters.len() - 1
        }
    };
    let entry = &mut series.characters[index];
    set(&mut entry.names_ja, japanese);
    set(&mut entry.reading, edit.reading.map(text));
    set(&mut entry.gender, edit.gender);
    set(&mut entry.english, edit.english.map(text));
    set(&mut entry.note, edit.note.map(text));
    set(&mut entry.always_send, edit.always_send);
    Ok(())
}

fn set_term(series: &mut Series, id: &str, edit: TermEdit) -> Result<()> {
    ensure!(
        !series.characters.iter().any(|entry| entry.id == id),
        "the series has it as a character, not a term"
    );
    let japanese = edit.japanese.map(names);
    let index = match series.terms.iter().position(|entry| entry.id == id) {
        Some(index) => index,
        None => {
            has_japanese(japanese.as_deref())?;
            series.terms.push(Term {
                id: id.to_owned(),
                source_ja: Vec::new(),
                english: None,
                note: None,
                always_send: false,
                category: None,
            });
            series.terms.len() - 1
        }
    };
    let entry = &mut series.terms[index];
    set(&mut entry.source_ja, japanese);
    set(&mut entry.category, edit.category.map(Some));
    set(&mut entry.english, edit.english.map(text));
    set(&mut entry.note, edit.note.map(text));
    set(&mut entry.always_send, edit.always_send);
    Ok(())
}

/// A new entry needs its Japanese, which also catches a mistyped ID: it would add an entry in
/// place of changing the one meant.
fn has_japanese(japanese: Option<&[String]>) -> Result<()> {
    ensure!(
        japanese.is_some_and(|names| !names.is_empty()),
        "the series has no entry with this ID, and a new one needs its Japanese"
    );
    Ok(())
}

fn set<T>(field: &mut T, value: Option<T>) {
    if let Some(value) = value {
        *field = value;
    }
}

fn text(text: String) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Split at commas, as the window does: it shows the list as one comma-separated cell, so a name
/// holding a comma would come apart at its next save.
fn names(names: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for name in names.iter().flat_map(|names| names.split([',', '、'])) {
        let name = name.trim();
        if !name.is_empty() && !out.iter().any(|other| other == name) {
            out.push(name.to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series() -> Series {
        let mut series = Series::new("test", None);
        series.characters.push(Character {
            id: "tomo".into(),
            names_ja: vec!["トモ".into()],
            reading: Some("ともだ".into()),
            gender: Gender::Male,
            english: Some("Tomo".into()),
            note: Some("a note".into()),
            always_send: true,
        });
        series.terms.push(Term {
            id: "guild".into(),
            source_ja: vec!["ギルド".into()],
            english: Some("guild".into()),
            note: None,
            always_send: false,
            category: Some(Category::Organization),
        });
        series
    }

    fn list(names: &[&str]) -> Option<Vec<String>> {
        Some(names.iter().map(|name| (*name).to_owned()).collect())
    }

    #[test]
    fn a_change_keeps_every_field_it_leaves_out() {
        let before = series();
        let applied = apply(
            &before,
            vec![CharacterEdit {
                id: "tomo".into(),
                english: Some("Tomoda".into()),
                note: Some(" ".into()),
                ..Default::default()
            }],
            Vec::new(),
        );
        let mut wanted = before.characters[0].clone();
        wanted.english = Some("Tomoda".into());
        wanted.note = None;
        assert_eq!(applied.series.characters, [wanted]);
        assert_eq!(applied.series.terms, before.terms);
        let fields: Vec<_> = applied
            .changes
            .iter()
            .map(|change| (change.field.as_deref().unwrap(), change.before.as_str()))
            .collect();
        assert_eq!(fields, [("english", "Tomo"), ("note", "a note")]);
        assert!(applied.refused.is_empty());
    }

    #[test]
    fn new_entries_go_in_after_the_ones_there() {
        let applied = apply(
            &series(),
            vec![CharacterEdit {
                id: " aki ".into(),
                japanese: list(&["アキ、アキラ", "アキ", ""]),
                ..Default::default()
            }],
            vec![TermEdit {
                id: "tower".into(),
                japanese: list(&["塔"]),
                category: Some(Category::Place),
                ..Default::default()
            }],
        );
        assert_eq!(applied.series.characters[1].id, "aki");
        assert_eq!(applied.series.characters[1].names_ja, ["アキ", "アキラ"]);
        assert_eq!(applied.series.characters[1].gender, Gender::Unknown);
        assert_eq!(applied.series.terms[1].category, Some(Category::Place));
        assert_eq!(applied.changes.len(), 2);
        assert!(applied.changes.iter().all(|change| change.field.is_none()));
        applied.series.validate().unwrap();
    }

    #[test]
    fn a_bad_entry_is_refused_and_the_rest_goes_in() {
        let term = |id: &str, japanese| TermEdit {
            id: id.into(),
            japanese,
            ..Default::default()
        };
        let applied = apply(
            &series(),
            vec![CharacterEdit {
                id: "guild".into(),
                ..Default::default()
            }],
            vec![
                term("unknown", list(&["謎"])),
                term("tomo", None),
                term("giuld", None),
                term("", list(&["塔"])),
                term("tower", list(&["塔"])),
                term("tower", list(&["城"])),
            ],
        );
        let refused: Vec<_> = applied
            .refused
            .iter()
            .map(|refused| refused.id.as_str())
            .collect();
        assert_eq!(refused, ["guild", "unknown", "tomo", "giuld", "", "tower"]);
        assert_eq!(applied.series.terms.len(), 2);
        assert_eq!(applied.series.terms[1].source_ja, ["塔"]);
        applied.series.validate().unwrap();
    }

    #[test]
    fn setting_what_is_there_already_changes_nothing() {
        let applied = apply(
            &series(),
            Vec::new(),
            vec![TermEdit {
                id: "guild".into(),
                english: Some("guild".into()),
                ..Default::default()
            }],
        );
        assert!(applied.changes.is_empty() && applied.refused.is_empty());
    }
}
