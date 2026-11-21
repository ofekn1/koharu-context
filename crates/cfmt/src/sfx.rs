//! The SFX glossary: one list of sound effects and their chosen English, shared by every
//! series, so the same SFX reads the same from series to series.
//!
//! ```text
//! Series/_shared/sfx.json      the glossary
//! Series/_shared/.backup/      every sfx.json a save replaced
//! ```
//!
//! A series ID can't start with `_`, so `_shared` is never a series, and having no `series.json`,
//! the series list skips it. The glossary is a lookup only: a block of type *sfx* picks an entry,
//! which writes its Japanese and English on the block as the user's. Send never gets it; sending it
//! needs a harness measurement first.

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;

use crate::series::{Library, save_with_backup};

pub const SCHEMA_VERSION: u64 = 1;
pub const DIR: &str = "_shared";
pub const FILE: &str = "sfx.json";

/// One sound effect. A pick writes the first form as the block's Japanese.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Sfx {
    pub source_ja: Vec<String>,
    pub english: String,
    pub note: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Glossary {
    schema_version: u64,
    sfx: Vec<Sfx>,
}

fn validate(sfx: &[Sfx]) -> Result<()> {
    for entry in sfx {
        ensure!(
            entry.source_ja.iter().any(|form| !form.trim().is_empty()),
            "an SFX has no Japanese"
        );
        ensure!(
            !entry.english.trim().is_empty(),
            "the SFX {:?} has no English",
            entry.source_ja[0]
        );
    }
    Ok(())
}

/// The glossary, in its saved order. Empty until the first save.
pub fn load(library: &Library) -> Result<Vec<Sfx>> {
    let path = library.root().join(DIR).join(FILE);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    let read = || -> Result<Vec<Sfx>> {
        // The version first, so an old file says so instead of naming a field.
        let value: Value = serde_json::from_str(&text)?;
        let version = value
            .get("schema_version")
            .and_then(Value::as_u64)
            .context("schema_version is missing")?;
        ensure!(
            version == SCHEMA_VERSION,
            "sfx.json is version {version}, and this app reads only version {SCHEMA_VERSION}"
        );
        let glossary: Glossary = serde_json::from_value(value)?;
        validate(&glossary.sfx)?;
        Ok(glossary.sfx)
    };
    read().with_context(|| format!("{} is invalid", path.display()))
}

/// Saves the glossary, first copying the file it replaces to `.backup/`.
pub fn save(library: &Library, sfx: Vec<Sfx>) -> Result<()> {
    validate(&sfx)?;
    let dir = library.root().join(DIR);
    std::fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let glossary = Glossary {
        schema_version: SCHEMA_VERSION,
        sfx,
    };
    save_with_backup(
        &dir,
        FILE,
        &(serde_json::to_string_pretty(&glossary)? + "\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(japanese: &str, english: &str) -> Sfx {
        Sfx {
            source_ja: vec![japanese.to_owned()],
            english: english.to_owned(),
            note: None,
        }
    }

    #[test]
    fn the_glossary_saves_with_backups_outside_every_series() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().join("Series"));
        assert!(load(&library).unwrap().is_empty());

        save(&library, vec![entry("ドキドキ", "ba-dump")]).unwrap();
        let sfx = vec![entry("ドキドキ", "ba-dump"), entry("ゴゴゴ", "rumble")];
        save(&library, sfx.clone()).unwrap();
        assert_eq!(load(&library).unwrap(), sfx);

        let backups = std::fs::read_dir(root.path().join("Series/_shared/.backup"))
            .unwrap()
            .count();
        assert_eq!(backups, 1);
        // No series.json, so the series list doesn't show it.
        assert!(library.list().unwrap().is_empty());
    }

    #[test]
    fn an_entry_needs_japanese_and_english() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().to_owned());
        assert!(save(&library, vec![entry("ゴゴゴ", " ")]).is_err());
        assert!(save(&library, vec![entry("", "rumble")]).is_err());
        assert!(!root.path().join(DIR).join(FILE).exists());
    }

    #[test]
    fn another_version_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().to_owned());
        std::fs::create_dir_all(root.path().join(DIR)).unwrap();
        std::fs::write(
            root.path().join(DIR).join(FILE),
            r#"{"schema_version": 2, "sfx": []}"#,
        )
        .unwrap();
        let error = format!("{:#}", load(&library).unwrap_err());
        assert!(error.contains("version 2"), "{error}");
    }
}
