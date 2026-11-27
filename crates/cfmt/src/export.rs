//! A series chapter's export: its fixed place in the series folder, its ComicInfo.xml,
//! and the record the *Exported* status reads. The rendering is upstream's export, in
//! `commands/output.rs`, which both *File → Export* and the series home go through.
//!
//! `export/` holds only what an export can make again, so the series backup leaves it out, record
//! and all: a restored chapter reads *Lettered* until it's exported again.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::series::{Chapter, Library, Move, Series};

/// The folder in a series' folder that holds its chapters' exports.
pub const EXPORT: &str = "export";
const RECORD: &str = "exported.json";

/// What an export writes: one CBZ, or a folder of page images or PSDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Cbz,
    Pages,
    Psd,
}

impl Kind {
    /// Each kind has its own name, so a CBZ and a folder of pages can sit side by side.
    fn file_name(self, chapter: &str) -> String {
        match self {
            Self::Cbz => format!("{chapter}.cbz"),
            Self::Pages => chapter.to_owned(),
            Self::Psd => format!("{chapter}-psd"),
        }
    }
}

/// Where a chapter's export of `kind` goes: `export/ch03.cbz`, `export/ch03/` or `export/ch03-psd/`.
pub fn place(library: &Library, series: &str, chapter: &str, kind: Kind) -> Result<PathBuf> {
    crate::series::validate_id(chapter, "chapter ID")?;
    Ok(library
        .dir(series)?
        .join(EXPORT)
        .join(kind.file_name(chapter)))
}

/// The chapter's exports, as a rename from `from` to `to` moves them.
pub fn renames(library: &Library, series: &str, from: &str, to: &str) -> Result<Vec<Move>> {
    let mut moves = Vec::new();
    for kind in [Kind::Cbz, Kind::Pages, Kind::Psd] {
        let old = place(library, series, from, kind)?;
        if old.exists() {
            moves.push(Move {
                from: old,
                to: place(library, series, to, kind)?,
                names_chapter: false,
            });
        }
    }
    Ok(moves)
}

/// Moves the chapter's record to its new ID, after [`renames`] moved its export.
pub fn rename_record(library: &Library, series: &str, from: &str, to: &str) -> Result<()> {
    let mut exported = read(library, series)?;
    let Some(mut record) = exported.remove(from) else {
        return Ok(());
    };
    if let Some(rest) = record.file.strip_prefix(from) {
        record.file = format!("{to}{rest}");
    }
    exported.insert(to.to_owned(), record);
    write(library, series, &exported)
}

/// The revision of a chapter's project that its last export was made from, and what it wrote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exported {
    pub revision: u64,
    /// The export's file or folder name in `export/`.
    pub file: String,
}

fn record_path(library: &Library, series: &str) -> Result<PathBuf> {
    Ok(library.dir(series)?.join(EXPORT).join(RECORD))
}

/// Each chapter's last export, by chapter ID. Empty when nothing has been exported.
pub fn read(library: &Library, series: &str) -> Result<BTreeMap<String, Exported>> {
    let path = record_path(library, series)?;
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("failed to read {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error).with_context(|| format!("failed to read {}", path.display())),
    }
}

/// Records that `chapter` at `revision` was exported to `written`, a path in `export/`.
pub fn record(
    library: &Library,
    series: &str,
    chapter: &str,
    revision: u64,
    written: &Path,
) -> Result<()> {
    let file = written
        .file_name()
        .and_then(|name| name.to_str())
        .context("an export has no file name")?
        .to_owned();
    let mut exported = read(library, series)?;
    exported.insert(chapter.to_owned(), Exported { revision, file });
    write(library, series, &exported)
}

fn write(library: &Library, series: &str, exported: &BTreeMap<String, Exported>) -> Result<()> {
    let path = record_path(library, series)?;
    let folder = path.parent().context("the export record has no folder")?;
    std::fs::create_dir_all(folder)?;
    let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
    serde_json::to_writer_pretty(&mut temporary, exported)?;
    temporary
        .persist(&path)
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

/// Whether `chapter`'s last export was made from `revision`, and is still there.
pub fn is_current(
    library: &Library,
    series: &str,
    exported: &BTreeMap<String, Exported>,
    chapter: &str,
    revision: u64,
) -> bool {
    exported.get(chapter).is_some_and(|exported| {
        exported.revision == revision
            && library
                .dir(series)
                .is_ok_and(|dir| dir.join(EXPORT).join(&exported.file).exists())
    })
}

/// The ComicInfo.xml a chapter's CBZ carries (the Anansi Project's schema, v2.0), for readers
/// such as Komga and Kavita.
pub fn comic_info(series: &Series, chapter: &Chapter, pages: usize) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ComicInfo \
         xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n",
    );
    let mut field = |name: &str, value: &str| {
        xml.push_str(&format!("  <{name}>{}</{name}>\n", escape(value)));
    };
    field("Series", series.display_title());
    if let Some(title) = &chapter.title {
        field("Title", title);
    }
    if let Some(number) = number(&chapter.id) {
        field("Number", &number);
    }
    field("PageCount", &pages.to_string());
    field("LanguageISO", "en");
    // The pages read right to left.
    field("Manga", "YesAndRightToLeft");
    xml.push_str("</ComicInfo>\n");
    xml
}

/// The chapter number in an ID such as `ch05` or `ch12.5`, without leading zeros.
fn number(id: &str) -> Option<String> {
    let start = id.find(|character: char| character.is_ascii_digit())?;
    let digits = &id[start..];
    let end = digits
        .find(|character: char| !(character.is_ascii_digit() || character == '.'))
        .unwrap_or(digits.len());
    let number = digits[..end].trim_end_matches('.');
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    Some(if fraction.is_empty() {
        whole.to_owned()
    } else {
        format!("{whole}.{fraction}")
    })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_come_from_the_id() {
        assert_eq!(number("ch05").as_deref(), Some("5"));
        assert_eq!(number("ch12.5").as_deref(), Some("12.5"));
        assert_eq!(number("ch00").as_deref(), Some("0"));
        assert_eq!(number("ch3-extra").as_deref(), Some("3"));
        assert_eq!(number("extra"), None);
    }

    #[test]
    fn comic_info_escapes_and_skips_what_is_missing() {
        let series = Series::new("example-series", Some("Tea & <Cake>".to_owned()));
        let chapter = Chapter {
            id: "ch07".to_owned(),
            title: None,
            project: "chapters/ch07.khrproj".to_owned(),
            site_url: None,
        };
        let xml = comic_info(&series, &chapter, 24);
        assert!(xml.contains("<Series>Tea &amp; &lt;Cake&gt;</Series>"));
        assert!(xml.contains("<Number>7</Number>"));
        assert!(xml.contains("<PageCount>24</PageCount>"));
        assert!(!xml.contains("<Title>"));
    }

    #[test]
    fn the_record_is_current_only_for_its_revision_and_while_its_file_is_there() -> Result<()> {
        let root = tempfile::tempdir()?;
        let library = Library::new(root.path().to_owned());
        let series = "example-series";
        std::fs::create_dir_all(library.dir(series)?)?;
        assert!(read(&library, series)?.is_empty());

        let cbz = place(&library, series, "ch03", Kind::Cbz)?;
        record(&library, series, "ch03", 41, &cbz)?;
        let exported = read(&library, series)?;
        // Recorded, but the file isn't there.
        assert!(!is_current(&library, series, &exported, "ch03", 41));

        std::fs::write(&cbz, b"")?;
        assert!(is_current(&library, series, &exported, "ch03", 41));
        assert!(!is_current(&library, series, &exported, "ch03", 42));
        assert!(!is_current(&library, series, &exported, "ch04", 41));
        Ok(())
    }
}
