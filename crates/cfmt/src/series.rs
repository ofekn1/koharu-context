//! The series store: one folder per series, inside the fork's project library.
//!
//! ```text
//! Series/<series>/series.json             characters, terms, summary, notes and chapters
//! Series/<series>/cover.<ext>             the cover
//! Series/<series>/chapters/<id>.khrproj   each chapter's Koharu project
//! Series/<series>/.backup/                every series.json a save replaced
//! ```
//!
//! `series.json` is the Python prototype's format (`cfmt.schema.SeriesLabels`). Version 3 adds the
//! series home's fields and keeps version 2's as they are, so the Python harness reads a series made
//! here. Version 4 adds each entry's *Always send* pin. Version 5 adds the name scan's
//! *Not a name* words and each term's category, neither of which Send gets, and drops the harness's
//! scoring fields (`renderings`, `variants`). A series whose switch is on sends its summary,
//! translation notes (`notes`) and style rules, never the personal notes (`synopsis`). `style` and
//! the switch came then as optional fields of version 5, so a series saved before them loads
//! unchanged, with the switch off. Version 6 drops the saved OCR fixes (`ocr_fixes`), a removed feature.
//! The gallery's site addresses, the series' page on a site and each chapter's, came later as
//! optional fields of version 6, so a series saved before them loads unchanged, with none. So did
//! the fonts per tag ([`crate::font`]), with none set. Only a change an older file can't load as it
//! is takes a new version.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::Write as _,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;

use crate::{export, font::TagFonts, labels, runs::Runs};

pub const SCHEMA_VERSION: u64 = 6;
pub const FILE: &str = "series.json";
pub const CHAPTERS: &str = "chapters";
const BACKUPS: &str = ".backup";
const COVER: &str = "cover";

/// Speaker values that aren't character IDs, so no character or term may use them.
pub const RESERVED_IDS: [&str; 2] = ["unknown", "multiple"];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Gender {
    Male,
    Female,
    Nonbinary,
    #[default]
    Unknown,
}

/// `english` is the English to use, and the only English Send sees.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Character {
    pub id: String,
    pub names_ja: Vec<String>,
    pub reading: Option<String>,
    #[serde(default)]
    pub gender: Gender,
    pub english: Option<String>,
    pub note: Option<String>,
    /// Sent with every chapter, even where the match finds no line of theirs.
    #[serde(default)]
    pub always_send: bool,
}

/// What kind of thing a term is, to sort and filter a long glossary by. A fixed list, so
/// one series' categories match another's. Send never gets it.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    SkillOrSpell,
    Place,
    Item,
    TitleOrRank,
    Organization,
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Term {
    pub id: String,
    pub source_ja: Vec<String>,
    pub english: Option<String>,
    pub note: Option<String>,
    /// Sent with every chapter, even where the match finds no line with it.
    #[serde(default)]
    pub always_send: bool,
    /// None until the user picks one.
    #[serde(default)]
    pub category: Option<Category>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Chapter {
    pub id: String,
    pub title: Option<String>,
    /// The chapter's Koharu project, relative to the series folder.
    pub project: String,
    /// Its page on the site it was added from, which keeps it from being added twice.
    #[serde(default)]
    pub site_url: Option<String>,
}

/// `series.json`, version 6.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct Series {
    #[specta(type = f64)]
    pub schema_version: u64,
    /// The series ID, which is also its folder's name.
    pub series: String,
    pub title: Option<String>,
    pub summary: Option<String>,
    /// The window's *Personal notes*: the user's own, never sent.
    pub synopsis: Option<String>,
    /// The window's *Translation notes*, which Send gets with the summary.
    pub notes: Option<String>,
    /// How the series' English is written: honorifics, swearing, spelling, ellipses, SFX.
    #[serde(default)]
    pub style: Option<String>,
    /// Send sends the summary, the translation notes and the style rules. Off until the user turns it on for
    /// the series, once they're ready for every line to follow.
    #[serde(default)]
    pub send_series_text: bool,
    /// The cover's file name in the series folder.
    pub cover: Option<String>,
    /// The series' page on a site the gallery reads, where Add chapter starts.
    #[serde(default)]
    pub site_url: Option<String>,
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    #[serde(default)]
    pub characters: Vec<Character>,
    #[serde(default)]
    pub terms: Vec<Term>,
    /// Words the user marked *Not a name* in the name scan, which it no longer lists.
    #[serde(default)]
    pub not_names: Vec<String>,
    /// The font per tag its chapters letter in. Each chapter keeps its own copy.
    #[serde(default)]
    pub fonts: TagFonts,
}

impl Series {
    pub fn new(id: &str, title: Option<String>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            series: id.to_owned(),
            title,
            summary: None,
            synopsis: None,
            notes: None,
            style: None,
            send_series_text: false,
            cover: None,
            site_url: None,
            chapters: Vec::new(),
            characters: Vec::new(),
            terms: Vec::new(),
            not_names: Vec::new(),
            fonts: TagFonts::default(),
        }
    }

    /// Reads `series.json` at the current version only. An older version is refused, not converted.
    /// The version is checked before the fields, so an old file says so instead of naming a field.
    pub fn from_json(text: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(text)?;
        let version = value
            .get("schema_version")
            .and_then(Value::as_u64)
            .context("schema_version is missing")?;
        ensure!(
            version == SCHEMA_VERSION,
            "series.json is version {version}, and this app reads only version {SCHEMA_VERSION}"
        );
        let series: Self = serde_json::from_value(value)?;
        series.validate()?;
        Ok(series)
    }

    pub fn to_json(&self) -> Result<String> {
        self.validate()?;
        Ok(serde_json::to_string_pretty(self)? + "\n")
    }

    /// The same rules as the Python model, so neither side writes a file the other rejects.
    pub fn validate(&self) -> Result<()> {
        validate_id(&self.series, "series ID")?;
        let mut seen = HashSet::new();
        for id in self.ids() {
            ensure!(!id.trim().is_empty(), "a character or term has no ID");
            ensure!(seen.insert(id), "id {id:?} is used twice");
            ensure!(
                !RESERVED_IDS.contains(&id.as_str()),
                "id {id:?} is reserved for speakers"
            );
        }
        let mut chapters = HashSet::new();
        let mut sites = HashSet::new();
        for chapter in &self.chapters {
            validate_id(&chapter.id, "chapter ID")?;
            ensure!(
                chapters.insert(chapter.id.to_lowercase()),
                "chapter {:?} is listed twice",
                chapter.id
            );
            if let Some(url) = &chapter.site_url {
                validate_site_url(url)?;
                ensure!(
                    sites.insert(url),
                    "chapter {:?} has the site address of another chapter",
                    chapter.id
                );
            }
        }
        if let Some(url) = &self.site_url {
            validate_site_url(url)?;
        }
        self.fonts.validate()?;
        if let Some(cover) = &self.cover {
            ensure!(
                Path::new(cover).file_name() == Some(cover.as_ref()),
                "the cover must be a file in the series folder"
            );
        }
        Ok(())
    }

    /// Every character's and term's ID, characters first.
    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.characters
            .iter()
            .map(|character| &character.id)
            .chain(self.terms.iter().map(|term| &term.id))
    }

    /// The series with only the characters and terms in `ids`, in their order: the glossary a Send
    /// with fewer entries sends.
    pub fn only(&self, ids: &BTreeSet<String>) -> Self {
        let mut series = self.clone();
        series
            .characters
            .retain(|character| ids.contains(&character.id));
        series.terms.retain(|term| ids.contains(&term.id));
        series
    }

    pub fn display_title(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.series)
    }

    pub fn chapter(&self, id: &str) -> Result<&Chapter> {
        self.chapters
            .iter()
            .find(|chapter| chapter.id == id)
            .with_context(|| format!("{} has no chapter {id:?}", self.series))
    }
}

/// A site address is a web page's, as the gallery's site readers read them.
fn validate_site_url(url: &str) -> Result<()> {
    ensure!(
        url.starts_with("https://") || url.starts_with("http://"),
        "the site address {url:?} isn't a web page's"
    );
    Ok(())
}

/// IDs name folders and files, so they stay short and plain.
pub fn validate_id(id: &str, what: &str) -> Result<()> {
    let plain = !id.is_empty()
        && id.len() <= 64
        && id.starts_with(|first: char| first.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-_.".contains(character))
        && !id.ends_with('.');
    ensure!(
        plain,
        "{what} {id:?} must be letters, digits, '-', '_' or '.', and start with a letter or digit"
    );
    let stem = id.split('.').next().unwrap_or(id).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|digit: char| ('1'..='9').contains(&digit)));
    ensure!(!reserved, "{what} {id:?} is a name Windows reserves");
    Ok(())
}

/// Saves `text` as `dir/name`, first copying the file it replaces to `dir/.backup/` as
/// `<stem>-<milliseconds>.json`. Written atomically, so a crash never leaves half a file.
pub(crate) fn save_with_backup(dir: &Path, name: &str, text: &str) -> Result<()> {
    let path = dir.join(name);
    if path.is_file() {
        let backups = dir.join(BACKUPS);
        std::fs::create_dir_all(&backups)
            .with_context(|| format!("failed to create {}", backups.display()))?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let stem = Path::new(name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(name);
        std::fs::copy(&path, backups.join(format!("{stem}-{stamp}.json")))
            .with_context(|| format!("failed to back up {}", path.display()))?;
    }
    let mut file = tempfile::NamedTempFile::new_in(dir)
        .with_context(|| format!("failed to write in {}", dir.display()))?;
    file.write_all(text.as_bytes())?;
    file.persist(&path)
        .with_context(|| format!("failed to save {}", path.display()))?;
    Ok(())
}

/// A chapter's line, for "Comes up in": its Japanese, and the characters its tags name.
pub struct Line<'a> {
    pub source: &'a str,
    pub tagged: BTreeSet<&'a str>,
}

/// Entry ID to the number of lines it comes up in: a character where a line has one of their
/// Japanese names or its tags name them, a term where a line has one of its forms.
pub fn appearances(series: &Series, lines: &[Line<'_>]) -> BTreeMap<String, u32> {
    let count = |id: Option<&str>, forms: &[String]| -> u32 {
        let forms = forms
            .iter()
            .filter(|form| !form.is_empty())
            .collect::<Vec<_>>();
        lines
            .iter()
            .filter(|line| {
                id.is_some_and(|id| line.tagged.contains(id))
                    || forms.iter().any(|form| line.source.contains(form.as_str()))
            })
            .count() as u32
    };
    series
        .characters
        .iter()
        .map(|character| {
            let id = character.id.as_str();
            (character.id.clone(), count(Some(id), &character.names_ja))
        })
        .chain(
            series
                .terms
                .iter()
                .map(|term| (term.id.clone(), count(None, &term.source_ja))),
        )
        .collect()
}

/// The chapter's title in the newest backup that lists it. Backups are named by their time in
/// milliseconds, all the same length, so their names sort by time.
fn backed_up(dir: &Path, chapter: &str) -> Option<Chapter> {
    let mut backups = std::fs::read_dir(dir.join(BACKUPS))
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    backups.sort();
    backups.iter().rev().find_map(|path| {
        let series = Series::from_json(&std::fs::read_to_string(path).ok()?).ok()?;
        series.chapter(chapter).ok().cloned()
    })
}

/// What a delete takes besides the pages.
#[derive(Clone, Debug, Serialize, Type)]
pub struct Deleting {
    #[specta(type = f64)]
    pub runs: usize,
    #[specta(type = f64)]
    pub labels: usize,
}

pub struct Listed {
    pub id: String,
    pub series: Result<Series>,
}

#[derive(Clone)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn dir(&self, id: &str) -> Result<PathBuf> {
        validate_id(id, "series ID")?;
        Ok(self.root.join(id))
    }

    /// Every folder with a `series.json`, by title. One that doesn't load is listed with its error,
    /// so a typo in a hand edit shows up instead of hiding the series.
    pub fn list(&self) -> Result<Vec<Listed>> {
        if !self.root.is_dir() {
            return Ok(Vec::new());
        }
        let mut listed = std::fs::read_dir(&self.root)
            .with_context(|| format!("failed to read {}", self.root.display()))?
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().join(FILE).is_file())
            .filter_map(|entry| {
                let id = entry.file_name().to_str()?.to_owned();
                let series = self.load(&id);
                Some(Listed { id, series })
            })
            .collect::<Vec<_>>();
        listed.sort_by_cached_key(|listed| {
            let title = match &listed.series {
                Ok(series) => series.display_title().to_lowercase(),
                Err(_) => listed.id.to_lowercase(),
            };
            (title, listed.id.clone())
        });
        Ok(listed)
    }

    pub fn load(&self, id: &str) -> Result<Series> {
        let path = self.dir(id)?.join(FILE);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let series =
            Series::from_json(&text).with_context(|| format!("{} is invalid", path.display()))?;
        ensure!(
            series.series == id,
            "{} names the series {:?}, but its folder is {id:?}",
            path.display(),
            series.series
        );
        Ok(series)
    }

    pub fn create(&self, series: &Series) -> Result<()> {
        let dir = self.dir(&series.series)?;
        ensure!(
            !dir.exists(),
            "a series folder named {:?} already exists",
            series.series
        );
        std::fs::create_dir_all(dir.join(CHAPTERS))
            .with_context(|| format!("failed to create {}", dir.display()))?;
        self.save(series)
    }

    /// Saves `series.json`, first copying the one it replaces to `.backup/`.
    pub fn save(&self, series: &Series) -> Result<()> {
        save_with_backup(&self.dir(&series.series)?, FILE, &series.to_json()?)
    }

    /// Loads, changes and saves a series in one step.
    pub fn update(
        &self,
        id: &str,
        change: impl FnOnce(&mut Series) -> Result<()>,
    ) -> Result<Series> {
        let mut series = self.load(id)?;
        change(&mut series)?;
        self.save(&series)?;
        Ok(series)
    }

    /// Copies an image into the series folder as its cover, replacing the old one.
    pub fn set_cover(&self, id: &str, image: &Path) -> Result<Series> {
        let extension = image
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .context("the cover image has no file extension")?;
        let dir = self.dir(id)?;
        let name = format!("{COVER}.{extension}");
        let temporary = dir.join(format!(".{name}.tmp"));
        std::fs::copy(image, &temporary)
            .with_context(|| format!("failed to copy {}", image.display()))?;
        std::fs::rename(&temporary, dir.join(&name))?;
        self.update(id, |series| {
            if let Some(old) = series.cover.replace(name.clone())
                && old != name
            {
                std::fs::remove_file(dir.join(old)).ok();
            }
            Ok(())
        })
    }

    pub fn cover(&self, series: &Series) -> Result<Option<PathBuf>> {
        let Some(cover) = &series.cover else {
            return Ok(None);
        };
        let path = self.dir(&series.series)?.join(cover);
        Ok(path.is_file().then_some(path))
    }

    /// Where a new chapter's Koharu project goes.
    pub fn new_project_path(&self, series: &Series, chapter: &str) -> Result<(String, PathBuf)> {
        validate_id(chapter, "chapter ID")?;
        ensure!(
            series.chapter(chapter).is_err(),
            "{} already has a chapter {chapter:?}",
            series.display_title()
        );
        let relative = format!("{CHAPTERS}/{chapter}.khrproj");
        let path = self.dir(&series.series)?.join(&relative);
        ensure!(!path.exists(), "{} already exists", path.display());
        Ok((relative, path))
    }

    /// The runs and labels a chapter has, or the whole series with `chapter` None, for the delete
    /// warning. The pages are the series home's own count.
    pub fn deleting(&self, id: &str, chapter: Option<&str>) -> Result<Deleting> {
        let dir = self.dir(id)?;
        let runs = Runs::new(&dir);
        Ok(match chapter {
            Some(chapter) => Deleting {
                runs: runs.chapter_runs(id, chapter)?.len(),
                labels: usize::from(labels::path(&dir, chapter).is_file()),
            },
            None => Deleting {
                runs: runs.all()?.len(),
                labels: std::fs::read_dir(dir.join(labels::LABELS)).map_or(0, |entries| {
                    entries
                        .filter_map(|entry| entry.ok())
                        .filter(|entry| entry.path().is_file())
                        .count()
                }),
            },
        })
    }

    /// Moves a chapter's project to the Recycle Bin and takes it out of `series.json`. Its runs, asks
    /// and labels go too only `with_runs`, since the saved runs are what later Send changes are
    /// measured against (the user's call).
    pub fn delete_chapter(&self, id: &str, chapter: &str, with_runs: bool) -> Result<Series> {
        let series = self.load(id)?;
        let project = self.project_path(&series, series.chapter(chapter)?)?;
        if project.exists() {
            trash::delete(&project).with_context(|| {
                format!("failed to move {} to the Recycle Bin", project.display())
            })?;
        }
        if with_runs {
            let dir = self.dir(id)?;
            Runs::new(&dir).trash_chapter(id, chapter)?;
            crate::ask::Asks::new(&dir).trash_chapter(chapter)?;
            let labels = labels::path(&dir, chapter);
            if labels.is_file() {
                trash::delete(&labels).with_context(|| {
                    format!("failed to move {} to the Recycle Bin", labels.display())
                })?;
            }
        }
        self.update(id, |series| {
            series.chapters.retain(|listed| listed.id != chapter);
            Ok(())
        })
    }

    /// Loads the series, first adding back each chapter whose project is in `chapters/` but not in
    /// `series.json`, such as one restored from the Recycle Bin after a delete. It gets the title
    /// and site address the newest backup gave it, unless a listed chapter has that address now. A
    /// folder named for a chapter the series already has stays out.
    pub fn restore_chapters(&self, id: &str) -> Result<Series> {
        let series = self.load(id)?;
        let dir = self.dir(id)?;
        let Ok(entries) = std::fs::read_dir(dir.join(CHAPTERS)) else {
            return Ok(series);
        };
        let mut found = Vec::new();
        for entry in entries.filter_map(|entry| entry.ok()) {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Some(chapter) = name.strip_suffix(".khrproj") else {
                continue;
            };
            let project = format!("{CHAPTERS}/{name}");
            let listed = series
                .chapters
                .iter()
                .any(|listed| listed.id == chapter || listed.project == project);
            if listed || !entry.path().is_dir() || validate_id(chapter, "chapter ID").is_err() {
                continue;
            }
            let backed_up = backed_up(&dir, chapter);
            let site_url = backed_up
                .as_ref()
                .and_then(|backed_up| backed_up.site_url.clone())
                .filter(|url| {
                    !series
                        .chapters
                        .iter()
                        .chain(&found)
                        .any(|listed| listed.site_url.as_ref() == Some(url))
                });
            found.push(Chapter {
                id: chapter.to_owned(),
                title: backed_up.and_then(|backed_up| backed_up.title),
                project,
                site_url,
            });
        }
        if found.is_empty() {
            return Ok(series);
        }
        self.update(id, |series| {
            series.chapters.extend(found);
            Ok(())
        })
    }

    /// Moves the whole series folder to the Recycle Bin: chapters, runs, labels and backups.
    pub fn delete(&self, id: &str) -> Result<()> {
        let dir = self.dir(id)?;
        ensure!(dir.join(FILE).is_file(), "there's no series {id:?}");
        trash::delete(&dir)
            .with_context(|| format!("failed to move {} to the Recycle Bin", dir.display()))
    }

    pub fn project_path(&self, series: &Series, chapter: &Chapter) -> Result<PathBuf> {
        let relative = Path::new(&chapter.project);
        ensure!(
            relative.is_relative()
                && relative
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
            "chapter {:?}'s project must be inside the series folder",
            chapter.id
        );
        Ok(self.dir(&series.series)?.join(relative))
    }

    /// Changes a chapter's title, and its ID when `to` differs. A new ID moves everything
    /// named by it: the project, each run's translation and call logs, the labels and the export.
    /// Every target is checked to be free before anything moves. The chapter must be closed.
    pub fn rename_chapter(
        &self,
        id: &str,
        from: &str,
        to: &str,
        title: Option<String>,
    ) -> Result<Series> {
        let series = self.load(id)?;
        let chapter = series.chapter(from)?.clone();
        if to == from {
            return self.update(id, |series| {
                series
                    .chapters
                    .iter_mut()
                    .filter(|listed| listed.id == from)
                    .for_each(|listed| listed.title = title.clone());
                Ok(())
            });
        }
        let (relative, project) = self.new_project_path(&series, to)?;
        let dir = self.dir(id)?;
        let mut moves = vec![Move {
            from: self.project_path(&series, &chapter)?,
            to: project,
            names_chapter: false,
        }];
        moves.extend(Runs::new(&dir).renames(id, from, to)?);
        moves.extend(labels::renames(&dir, from, to));
        moves.extend(export::renames(self, id, from, to)?);
        for planned in &moves {
            ensure!(
                !planned.to.exists(),
                "{} already exists, so {from} can't become {to}",
                planned.to.display()
            );
        }
        for planned in &moves {
            planned.apply(to)?;
        }
        export::rename_record(self, id, from, to)?;
        self.update(id, |series| {
            let listed = series
                .chapters
                .iter_mut()
                .find(|listed| listed.id == from)
                .with_context(|| format!("{from} is no longer in the series"))?;
            listed.id = to.to_owned();
            listed.title = title;
            listed.project = relative;
            Ok(())
        })
    }
}

/// `text` with its top-level `chapter` set to `chapter`. Only that value's text changes, so the
/// file keeps its key order and layout, as the harness wrote it.
fn rename_in_json(text: &str, chapter: &str) -> Result<String> {
    let value: Value = serde_json::from_str(text)?;
    let Some(from) = value.get("chapter").and_then(Value::as_str) else {
        return Ok(text.to_owned());
    };
    // The top-level key comes before any nested one in the files that have it (the runs' and the
    // labels' own order), and the result is checked below either way.
    let pattern = regex::Regex::new(&format!(
        r#""chapter"(\s*):(\s*){}"#,
        regex::escape(&serde_json::to_string(from)?)
    ))?;
    let replacement = format!(
        r#""chapter"${{1}}:${{2}}{}"#,
        serde_json::to_string(chapter)?
    );
    let renamed = pattern.replacen(text, 1, replacement.as_str()).into_owned();
    let check: Value = serde_json::from_str(&renamed)?;
    ensure!(
        check.get("chapter").and_then(Value::as_str) == Some(chapter),
        "its first \"chapter\" key isn't the top-level one"
    );
    Ok(renamed)
}

/// A chapter ID guessed from a folder's or file's name, or a site's chapter title: the number
/// after "ch" or "chapter" when there is one, or else the first number, as `chNN`. So
/// "Chapter 5" gives ch05, "Vol 2 Ch 12.5" gives ch12.5 and "第59話" gives ch59. Full-width
/// digits, as Japanese sites write them, count as their ASCII ones, so "第８８話" gives ch88, and
/// so do kanji numerals after 第, so "第二十八章" gives ch28. A site that splits a chapter into
/// parts circles the part's number after it, so "第二十八章 ミリア⑩" gives ch28.10, or puts it
/// after a dash, so "第50話-1" gives ch50.1. None when the name has no number.
pub fn chapter_id_from_name(name: &str) -> Option<String> {
    let name = name
        .chars()
        .map(|character| match character {
            '０'..='９' => char::from(b'0' + (character as u32 - '０' as u32) as u8),
            '．' => '.',
            other => other,
        })
        .collect::<String>();
    let number = r"([0-9]+(?:\.[0-9]+)?)";
    let after_chapter = regex::Regex::new(&format!(r"(?i)\bch(?:apter)?\.?\s*{number}")).ok()?;
    let after_dai = regex::Regex::new(&format!(
        r"第\s*(?:{number}|([〇零一二三四五六七八九十百千]+))"
    ))
    .ok()?;
    let any = regex::Regex::new(number).ok()?;
    let dashed_part = regex::Regex::new(r"^[話章]\s*[-－−‐–]\s*([0-9]+)").ok()?;
    let (found, end) = if let Some(captures) = after_chapter.captures(&name) {
        let found = captures.get(1)?;
        (found.as_str().to_owned(), found.end())
    } else if let Some(captures) = after_dai.captures(&name) {
        match captures.get(1) {
            Some(found) => (found.as_str().to_owned(), found.end()),
            None => {
                let found = captures.get(2)?;
                (kanji_number(found.as_str())?.to_string(), found.end())
            }
        }
    } else {
        let found = any.captures(&name)?.get(1)?;
        (found.as_str().to_owned(), found.end())
    };
    let (whole, fraction) = found.split_once('.').unwrap_or((&found, ""));
    let whole = whole.trim_start_matches('0');
    let whole = format!("{:0>2}", if whole.is_empty() { "0" } else { whole });
    let fraction = if fraction.is_empty() {
        let rest = &name[end..];
        dashed_part
            .captures(rest)
            .and_then(|captures| captures.get(1)?.as_str().parse().ok())
            .or_else(|| rest.chars().find_map(circled_number))
            .map(|part: u32| part.to_string())
    } else {
        Some(fraction.to_owned())
    };
    Some(match fraction {
        None => format!("ch{whole}"),
        Some(fraction) => format!("ch{whole}.{fraction}"),
    })
}

/// A number written in kanji numerals: with units, as "二十八" or "百五", or digit by digit, as
/// "一〇二".
fn kanji_number(text: &str) -> Option<u32> {
    let digit = |character| {
        "〇一二三四五六七八九"
            .chars()
            .position(|listed| listed == character)
    };
    let mut total = 0;
    let mut current = None;
    let mut positional = 0;
    let mut units = false;
    for character in text.chars() {
        let unit = match character {
            '十' => 10,
            '百' => 100,
            '千' => 1000,
            '零' => {
                current = Some(0);
                positional *= 10;
                continue;
            }
            other => {
                let value = digit(other)? as u32;
                current = Some(value);
                positional = positional * 10 + value;
                continue;
            }
        };
        units = true;
        total += current.unwrap_or(1) * unit;
        current = None;
    }
    Some(if units {
        total + current.unwrap_or(0)
    } else {
        positional
    })
}

/// The number a circled digit stands for: ① to ⑳, ㉑ to ㉟ and ㊱ to ㊿.
fn circled_number(character: char) -> Option<u32> {
    let code = character as u32;
    match code {
        0x2460..=0x2473 => Some(code - 0x2460 + 1),
        0x3251..=0x325F => Some(code - 0x3251 + 21),
        0x32B1..=0x32BF => Some(code - 0x32B1 + 36),
        _ => None,
    }
}

/// A file or folder a chapter's rename moves. Each owner lists its own: the runs, the
/// labels and the export.
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
    /// A JSON file whose top-level `chapter` is the chapter's ID, so it's written with the new one.
    pub names_chapter: bool,
}

impl Move {
    fn apply(&self, chapter: &str) -> Result<()> {
        if self.names_chapter {
            let text = std::fs::read_to_string(&self.from)
                .with_context(|| format!("failed to read {}", self.from.display()))?;
            let renamed = rename_in_json(&text, chapter).with_context(|| {
                format!("failed to rename the chapter in {}", self.from.display())
            })?;
            let mut file = tempfile::NamedTempFile::new_in(
                self.to.parent().context("a chapter's file has a folder")?,
            )?;
            file.write_all(renamed.as_bytes())?;
            file.persist(&self.to)
                .with_context(|| format!("failed to save {}", self.to.display()))?;
            return std::fs::remove_file(&self.from)
                .with_context(|| format!("failed to remove {}", self.from.display()));
        }
        if let Some(folder) = self.to.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // A project closed a moment ago can still be busy on Windows, so a move is tried again for
        // a couple of seconds.
        let mut tries = 0;
        loop {
            match std::fs::rename(&self.from, &self.to) {
                Ok(()) => return Ok(()),
                Err(_) if tries < 10 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!(
                            "failed to move {} to {}",
                            self.from.display(),
                            self.to.display()
                        )
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_series() -> Series {
        let mut series = Series::new("example-series", Some("Example Series".into()));
        series.characters.push(Character {
            id: "tomo".into(),
            names_ja: vec!["トモ".into()],
            reading: None,
            gender: Gender::Male,
            english: Some("Tomo".into()),
            note: None,
            always_send: false,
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
    fn an_older_version_is_refused() {
        for version in 1..SCHEMA_VERSION {
            let old = format!(r#"{{"schema_version": {version}, "series": "s"}}"#);
            let error = Series::from_json(&old).unwrap_err().to_string();
            assert!(error.contains(&format!("version {version}")), "{error}");
        }
    }

    #[test]
    fn a_round_trip_is_lossless_and_unknown_keys_fail() {
        let mut series = example_series();
        series.summary = Some("トモ's party".into());
        series.not_names.push("ラビリンス".into());
        series.chapters.push(Chapter {
            id: "ch03".into(),
            title: None,
            project: "chapters/ch03.khrproj".into(),
            site_url: None,
        });
        let text = series.to_json().unwrap();
        assert!(text.contains("\"schema_version\": 6"));
        assert!(text.contains("\"category\": \"skill_or_spell\""));
        assert!(text.contains("\"always_send\": false"));
        assert!(
            text.contains("トモ's party"),
            "kept as UTF-8, as Python writes it"
        );
        assert_eq!(Series::from_json(&text).unwrap(), series);
        let typo = text.replace("\"english\"", "\"englsh\"");
        assert!(Series::from_json(&typo).is_err());
        let newer = text.replace("\"schema_version\": 6", "\"schema_version\": 7");
        assert!(Series::from_json(&newer).is_err());
        let scored = text.replace("\"note\": null", "\"renderings\": [], \"note\": null");
        assert!(
            Series::from_json(&scored).is_err(),
            "the harness's fields are gone"
        );
    }

    #[test]
    fn site_addresses_save_as_they_load() {
        let mut series = example_series();
        series.site_url = Some("https://example.com/series/1".into());
        series.chapters.push(Chapter {
            id: "ch01".into(),
            title: Some("第1話".into()),
            project: "chapters/ch01.khrproj".into(),
            site_url: Some("https://example.com/episode/1".into()),
        });
        series.chapters.push(Chapter {
            id: "ch02".into(),
            title: None,
            project: "chapters/ch02.khrproj".into(),
            site_url: None,
        });
        let text = series.to_json().unwrap();
        assert!(text.contains("\"site_url\": \"https://example.com/episode/1\""));
        let loaded = Series::from_json(&text).unwrap();
        assert_eq!(loaded, series);
        assert_eq!(loaded.to_json().unwrap(), text);
        let mut without: Value = serde_json::from_str(&text).unwrap();
        without["chapters"][1]
            .as_object_mut()
            .unwrap()
            .remove("site_url");
        let without = without.to_string();
        assert_eq!(without.matches("site_url").count(), 2);
        assert_eq!(
            Series::from_json(&without).unwrap(),
            series,
            "a series saved before the site addresses loads with none"
        );

        series.chapters[1].site_url = series.chapters[0].site_url.clone();
        assert!(series.validate().is_err(), "a chapter added twice");
        series.chapters[1].site_url = Some("example.com/episode/2".into());
        assert!(series.validate().is_err(), "not a web page's address");
    }

    #[test]
    fn fonts_save_as_they_load_and_a_series_without_them_loads_with_none() {
        let mut series = example_series();
        let mut without: Value = serde_json::from_str(&series.to_json().unwrap()).unwrap();
        without.as_object_mut().unwrap().remove("fonts");
        assert!(
            Series::from_json(&without.to_string())
                .unwrap()
                .fonts
                .is_empty(),
            "a series saved before the fonts loads with none"
        );

        series.fonts = TagFonts {
            dialogue: Some(crate::font::TagFont {
                font: "CCWildWords".into(),
                weight: None,
                style: Some(koharu_scene::FontStyle::Italic),
            }),
            ..TagFonts::default()
        };
        let text = series.to_json().unwrap();
        assert!(text.contains("\"font\": \"CCWildWords\""));
        let loaded = Series::from_json(&text).unwrap();
        assert_eq!(loaded, series);
        assert_eq!(loaded.to_json().unwrap(), text);

        series.fonts.sfx = Some(crate::font::TagFont {
            font: " ".into(),
            weight: None,
            style: None,
        });
        assert!(series.validate().is_err(), "a font with no name");
    }

    #[test]
    fn ids_follow_the_python_rules() {
        let mut series = example_series();
        series.terms[0].id = "tomo".into();
        assert!(series.validate().is_err(), "an ID used twice");
        series.terms[0].id = "unknown".into();
        assert!(series.validate().is_err(), "a reserved speaker");
        assert!(validate_id("../x", "ID").is_err());
        assert!(validate_id("con", "ID").is_err());
        assert!(validate_id("com1.txt", "ID").is_err());
        assert!(validate_id("ch10.5", "ID").is_ok());
        assert!(validate_id("comics", "ID").is_ok());
    }

    #[test]
    fn appearances_count_lines() {
        let series = example_series();
        let line = |source, tagged: &[&'static str]| Line {
            source,
            tagged: tagged.iter().copied().collect(),
        };
        let lines = [
            line("トモ！", &["tomo"]),
            line("ヒールをかける", &[]),
            line("トモのヒール", &[]),
            line("…", &["tomo"]),
            line("…", &["heal"]),
        ];
        let counts = appearances(&series, &lines);
        assert_eq!(counts["tomo"], 3, "two by name, one more by its tags");
        assert_eq!(counts["heal"], 2, "terms count by their forms only");
    }

    #[test]
    fn the_library_saves_with_backups_and_keeps_projects_inside() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().join("Series"));
        let series = example_series();
        library.create(&series).unwrap();
        assert!(library.create(&series).is_err(), "the folder exists");
        let updated = library
            .update("example-series", |series| {
                series.notes = Some("note".into());
                Ok(())
            })
            .unwrap();
        assert_eq!(library.load("example-series").unwrap(), updated);
        let backups = std::fs::read_dir(root.path().join("Series/example-series/.backup"))
            .unwrap()
            .count();
        assert_eq!(backups, 1);
        let listed = library.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].series.is_ok());

        let (relative, path) = library.new_project_path(&updated, "ch03").unwrap();
        assert_eq!(relative, "chapters/ch03.khrproj");
        assert!(path.ends_with("example-series/chapters/ch03.khrproj"));
        let outside = Chapter {
            id: "x".into(),
            title: None,
            project: "../other/x.khrproj".into(),
            site_url: None,
        };
        assert!(library.project_path(&updated, &outside).is_err());
    }

    #[test]
    fn a_delete_counts_the_runs_and_labels_it_takes() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().join("Series"));
        library.create(&example_series()).unwrap();
        let dir = library.dir("example-series").unwrap();
        // One run holds two chapters, as the harness writes a run; the other only ch03.
        for (run, chapter) in [
            ("send/20261022-080855", "ch03"),
            ("send/20261022-080855", "ch04"),
            ("send/20261024-131311", "ch03"),
        ] {
            let path = dir.join("runs").join(run);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join(format!("example-series-{chapter}.json")), "{}").unwrap();
        }
        std::fs::create_dir_all(dir.join("labels")).unwrap();
        std::fs::write(labels::path(&dir, "ch03"), "{}").unwrap();

        let ch03 = library.deleting("example-series", Some("ch03")).unwrap();
        assert_eq!((ch03.runs, ch03.labels), (2, 1));
        let ch04 = library.deleting("example-series", Some("ch04")).unwrap();
        assert_eq!((ch04.runs, ch04.labels), (1, 0));
        let all = library.deleting("example-series", None).unwrap();
        assert_eq!((all.runs, all.labels), (2, 1));
    }

    #[test]
    fn a_chapter_restored_from_the_recycle_bin_comes_back_with_its_title() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().join("Series"));
        library.create(&example_series()).unwrap();
        let chapter = Chapter {
            id: "ch09".into(),
            title: Some("The Ninth".into()),
            project: "chapters/ch09.khrproj".into(),
            site_url: None,
        };
        library
            .update("example-series", |series| {
                series.chapters.push(chapter.clone());
                Ok(())
            })
            .unwrap();
        // Deleted: out of series.json, the backups still list it. Then the folder comes back.
        library
            .update("example-series", |series| {
                series.chapters.retain(|listed| listed.id != "ch09");
                Ok(())
            })
            .unwrap();
        let dir = library.dir("example-series").unwrap();
        std::fs::create_dir_all(dir.join("chapters/ch09.khrproj")).unwrap();
        std::fs::create_dir_all(dir.join("chapters/not-a-project")).unwrap();

        let restored = library.restore_chapters("example-series").unwrap();
        assert_eq!(restored.chapter("ch09").unwrap(), &chapter);
        assert_eq!(library.load("example-series").unwrap(), restored);
        let again = library.restore_chapters("example-series").unwrap();
        assert_eq!(again.chapters.len(), restored.chapters.len(), "added once");
    }

    #[test]
    fn a_batch_guesses_ids_from_names() {
        for (name, id) in [
            ("Chapter 5", Some("ch05")),
            ("ch059", Some("ch59")),
            ("Vol 2 Ch 12.5", Some("ch12.5")),
            ("Example Series 061 [scan]", Some("ch61")),
            ("第59話", Some("ch59")),
            ("第８８話　無心する女", Some("ch88")),
            ("第１２．５話", Some("ch12.5")),
            ("ch.100 Party", Some("ch100")),
            ("第一章　最初の村", Some("ch01")),
            ("第二十八章　ミリア⑩", Some("ch28.10")),
            ("第二十九章　フィッシュフライ①", Some("ch29.1")),
            ("第百五話", Some("ch105")),
            ("第一〇二話", Some("ch102")),
            ("第3話 その②", Some("ch03.2")),
            ("第50話-1", Some("ch50.1")),
            ("13話-2 Example", Some("ch13.2")),
            ("第５０話－１０", Some("ch50.10")),
            ("第5話 2026-12", Some("ch05")),
            ("extra", None),
        ] {
            assert_eq!(chapter_id_from_name(name).as_deref(), id, "{name}");
        }
    }

    #[test]
    fn a_rename_moves_what_the_id_names_and_refuses_a_clash() -> Result<()> {
        let root = tempfile::tempdir()?;
        let library = Library::new(root.path().join("Series"));
        let mut series = example_series();
        series.chapters = ["ch03", "ch04"]
            .map(|id| Chapter {
                id: id.into(),
                title: None,
                project: format!("{CHAPTERS}/{id}.khrproj"),
                site_url: None,
            })
            .into();
        library.create(&series)?;
        let dir = library.dir("example-series")?;
        for id in ["ch03", "ch04"] {
            std::fs::create_dir_all(dir.join(CHAPTERS).join(format!("{id}.khrproj")))?;
        }
        // One run holds both chapters.
        let run = dir.join("runs/send/20261022-080855");
        std::fs::create_dir_all(run.join("calls/example-series-ch03"))?;
        std::fs::create_dir_all(run.join("judge/example-series-ch03"))?;
        for id in ["ch03", "ch04"] {
            std::fs::write(
                run.join(format!("example-series-{id}.json")),
                format!(r#"{{"series": "example-series", "chapter": "{id}", "kept": 1}}"#),
            )?;
        }
        std::fs::create_dir_all(dir.join("labels"))?;
        std::fs::write(labels::path(&dir, "ch03"), r#"{"chapter": "ch03"}"#)?;
        let cbz = export::place(&library, "example-series", "ch03", export::Kind::Cbz)?;
        std::fs::create_dir_all(cbz.parent().unwrap())?;
        std::fs::write(&cbz, b"")?;
        export::record(&library, "example-series", "ch03", 7, &cbz)?;

        assert!(
            library
                .rename_chapter("example-series", "ch03", "ch04", None)
                .is_err(),
            "ch04 is taken"
        );
        let renamed =
            library.rename_chapter("example-series", "ch03", "ch05", Some("Party".into()))?;
        let ch05 = renamed.chapter("ch05")?;
        assert_eq!(ch05.title.as_deref(), Some("Party"));
        assert_eq!(ch05.project, "chapters/ch05.khrproj");
        assert!(renamed.chapter("ch03").is_err());
        assert!(dir.join("chapters/ch05.khrproj").is_dir());
        assert!(!dir.join("chapters/ch03.khrproj").exists());

        assert_eq!(
            std::fs::read_to_string(run.join("example-series-ch05.json"))?,
            r#"{"series": "example-series", "chapter": "ch05", "kept": 1}"#,
            "only the chapter changes, in place"
        );
        assert!(run.join("calls/example-series-ch05").is_dir());
        assert!(run.join("judge/example-series-ch05").is_dir());
        assert!(
            run.join("example-series-ch04.json").is_file(),
            "the run's other chapter stays"
        );
        let labels: Value =
            serde_json::from_str(&std::fs::read_to_string(labels::path(&dir, "ch05"))?)?;
        assert_eq!(labels["chapter"], "ch05");

        let exported = export::read(&library, "example-series")?;
        assert!(export::is_current(
            &library,
            "example-series",
            &exported,
            "ch05",
            7
        ));
        assert!(!exported.contains_key("ch03"));

        let retitled = library.rename_chapter("example-series", "ch05", "ch05", None)?;
        assert_eq!(retitled.chapter("ch05")?.title, None);
        Ok(())
    }
}
