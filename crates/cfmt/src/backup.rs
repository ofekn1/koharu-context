//! A series' backup: its whole folder in one zip, and the restore that puts it back.
//!
//! The zip holds `<series>/…`, the folder as it is on disk, so unzipping it by hand into the
//! library's `Series` folder gives what a restore gives. Everything goes in, `.backup/` too, since
//! it's small and a restored chapter's title comes from it. Only each chapter's `project.lock` stays
//! out: Koharu holds it while the chapter is open, and makes it again when the chapter opens. So
//! does `export/`, which an export can make again.

use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufReader, Read as _},
    path::{Component, Path},
};

use anyhow::{Context as _, Result, ensure};
use serde::Serialize;
use specta::Type;
use walkdir::WalkDir;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::series::{self, Library, Series};

const LOCK: &str = "project.lock";
/// A chapter's page images are JPEG or PNG already, so deflating them only costs time.
const BLOBS: &str = "blobs";
/// A Koharu project's two state files (`koharu-storage`). A project holds at least one.
const STATES: [&str; 2] = ["state-a.khr", "state-b.khr"];

#[derive(Clone, Debug, Serialize, Type)]
pub struct BackedUp {
    #[specta(type = f64)]
    pub chapters: usize,
    /// The zip's size.
    #[specta(type = f64)]
    pub bytes: u64,
}

/// The name a backup is offered under: `example-series-backup-2026-11-07.zip`.
pub fn file_name(id: &str) -> String {
    format!(
        "{id}-backup-{}.zip",
        chrono::Local::now().format("%Y-%m-%d")
    )
}

/// Writes the series folder to `zip`. It's written beside it first and moved into place at the
/// end, so a failed backup leaves no half zip, and never replaces a good one with one.
pub fn back_up(library: &Library, id: &str, zip: &Path) -> Result<BackedUp> {
    let series = library.load(id)?;
    let dir = library.dir(id)?;
    let folder = zip.parent().context("the backup's path has no folder")?;
    let temporary = tempfile::NamedTempFile::new_in(folder)
        .with_context(|| format!("failed to write in {}", folder.display()))?;
    let mut archive = ZipWriter::new(temporary);
    // An export can be made again, so it stays out.
    let exports = dir.join(crate::export::EXPORT);
    for entry in WalkDir::new(&dir)
        .min_depth(1)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| entry.path() != exports)
    {
        let entry = entry.with_context(|| format!("failed to read {}", dir.display()))?;
        let relative = entry.path().strip_prefix(&dir)?;
        let name = entry_name(id, relative)?;
        let deflate = !relative.components().any(|part| part.as_os_str() == BLOBS);
        let options = SimpleFileOptions::default().compression_method(if deflate {
            CompressionMethod::Deflated
        } else {
            CompressionMethod::Stored
        });
        if entry.file_type().is_dir() {
            // Kept even when empty, such as a new series' `chapters/`.
            archive.add_directory(name, options)?;
        } else if entry.file_type().is_file() && entry.file_name() != LOCK {
            let size = entry.metadata()?.len();
            archive.start_file(name, options.large_file(size >= u64::from(u32::MAX)))?;
            let mut file = File::open(entry.path())
                .with_context(|| format!("failed to read {}", entry.path().display()))?;
            io::copy(&mut file, &mut archive)
                .with_context(|| format!("failed to back up {}", entry.path().display()))?;
        }
    }
    let temporary = archive.finish()?;
    let bytes = temporary.as_file().metadata()?.len();
    temporary
        .persist(zip)
        .with_context(|| format!("failed to save {}", zip.display()))?;
    Ok(BackedUp {
        chapters: series.chapters.len(),
        bytes,
    })
}

/// `<series>/a/b`, with `/` on every system, as a zip names its entries.
fn entry_name(id: &str, relative: &Path) -> Result<String> {
    let mut name = id.to_owned();
    for part in relative.components() {
        let part = part
            .as_os_str()
            .to_str()
            .with_context(|| format!("{} has a name that isn't Unicode", relative.display()))?;
        name.push('/');
        name.push_str(part);
    }
    Ok(name)
}

/// Puts a series back from a backup, as a new series folder, and returns its ID. The whole zip is
/// checked before anything is written: one series folder, a `series.json` that loads and names
/// it, and a project for every chapter it lists. It never replaces a series: one with the same ID
/// has to be deleted first, so a restore can't lose work done since the backup.
pub fn restore(library: &Library, zip: &Path) -> Result<String> {
    let file = File::open(zip).with_context(|| format!("failed to open {}", zip.display()))?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .with_context(|| format!("{} isn't a zip", zip.display()))?;

    let mut top: Option<String> = None;
    let mut files = HashSet::new();
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        let path = entry
            .enclosed_name()
            .with_context(|| format!("{:?} would land outside the series folder", entry.name()))?;
        ensure!(!entry.is_symlink(), "{:?} is a link", entry.name());
        let mut parts = path.components().map(|part| match part {
            Component::Normal(part) => part.to_str(),
            _ => None,
        });
        let first = parts.next().flatten().context("an entry has no name")?;
        match &top {
            Some(top) => ensure!(
                top == first,
                "the backup holds more than one folder: {top:?} and {first:?}"
            ),
            None => top = Some(first.to_owned()),
        }
        if !entry.is_dir() {
            let rest = parts
                .collect::<Option<Vec<_>>>()
                .context("an entry's name isn't Unicode")?;
            files.insert(rest.join("/"));
        }
    }
    let id = top.context("the backup is empty")?;
    series::validate_id(&id, "the backup's folder")?;

    let mut text = String::new();
    archive
        .by_name(&format!("{id}/{}", series::FILE))
        .with_context(|| format!("the backup has no {id}/{}", series::FILE))?
        .read_to_string(&mut text)?;
    let series = Series::from_json(&text).context("the backup's series.json is invalid")?;
    ensure!(
        series.series == id,
        "the backup's series.json names the series {:?}, but its folder is {id:?}",
        series.series
    );
    for chapter in &series.chapters {
        // Checks the path stays inside the series folder.
        library.project_path(&series, chapter)?;
        let project = chapter.project.trim_end_matches('/');
        ensure!(
            STATES
                .iter()
                .any(|state| files.contains(&format!("{project}/{state}"))),
            "the backup has no project for chapter {:?} ({project})",
            chapter.id
        );
    }

    let target = library.dir(&id)?;
    ensure!(
        !target.exists(),
        "{} already exists. Delete it first to restore this backup",
        series.display_title()
    );
    let root = library.root();
    std::fs::create_dir_all(root)
        .with_context(|| format!("failed to create {}", root.display()))?;
    // Unzipped beside the library's series and moved in whole, so a failed restore leaves no half
    // series in the list. The temporary folder has no series.json at its top, so it's never listed.
    let staging = tempfile::tempdir_in(root)
        .with_context(|| format!("failed to write in {}", root.display()))?;
    archive
        .extract(staging.path())
        .with_context(|| format!("failed to unzip {}", zip.display()))?;
    std::fs::rename(staging.path().join(&id), &target)
        .with_context(|| format!("failed to move the series into {}", target.display()))?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use zip::write::SimpleFileOptions;

    use super::*;
    use crate::series::Chapter;

    /// Every file under `dir`, by its path with `/`, to its bytes.
    fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        WalkDir::new(dir)
            .into_iter()
            .map(Result::unwrap)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| {
                let relative = entry.path().strip_prefix(dir).unwrap();
                (
                    entry_name("", relative).unwrap(),
                    std::fs::read(entry.path()).unwrap(),
                )
            })
            .collect()
    }

    fn library_with_a_chapter() -> (tempfile::TempDir, Library) {
        let root = tempfile::tempdir().unwrap();
        let library = Library::new(root.path().join("Series"));
        library
            .create(&Series::new("example-series", None))
            .unwrap();
        library
            .update("example-series", |series| {
                series.chapters.push(Chapter {
                    id: "ch03".into(),
                    title: Some("Three".into()),
                    project: "chapters/ch03.khrproj".into(),
                    site_url: None,
                });
                Ok(())
            })
            .unwrap();
        let project = library
            .dir("example-series")
            .unwrap()
            .join("chapters/ch03.khrproj");
        std::fs::create_dir_all(project.join("blobs/02")).unwrap();
        std::fs::write(project.join("state-a.khr"), b"state").unwrap();
        std::fs::write(project.join("history.khrlog"), b"history").unwrap();
        std::fs::write(project.join("blobs/02/page"), [0xFF, 0xD8, 0xFF]).unwrap();
        std::fs::write(project.join(LOCK), b"").unwrap();
        let runs = library.dir("example-series").unwrap().join("runs/send/1");
        std::fs::create_dir_all(&runs).unwrap();
        std::fs::write(runs.join("example-series-ch03.json"), b"{}").unwrap();
        (root, library)
    }

    #[test]
    fn a_deleted_series_comes_back_as_it_was_without_its_locks() {
        let (root, library) = library_with_a_chapter();
        let dir = library.dir("example-series").unwrap();
        let mut before = tree(&dir);
        let zip = root.path().join("backup.zip");
        let backed_up = back_up(&library, "example-series", &zip).unwrap();
        assert_eq!(backed_up.chapters, 1);
        assert_eq!(backed_up.bytes, std::fs::metadata(&zip).unwrap().len());

        assert!(restore(&library, &zip).is_err(), "the series still exists");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(restore(&library, &zip).unwrap(), "example-series");
        before.remove("/chapters/ch03.khrproj/project.lock");
        assert_eq!(tree(&dir), before);
        assert!(
            dir.join(".backup").is_dir(),
            "series.json's backups come back too"
        );
        assert_eq!(
            library.list().unwrap().len(),
            1,
            "no staging folder is left listed"
        );
    }

    #[test]
    fn a_restore_checks_the_whole_zip_before_writing() {
        let (root, library) = library_with_a_chapter();
        let write = |name: &str, entries: &[(&str, &[u8])]| {
            let path = root.path().join(name);
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            for (entry, bytes) in entries {
                zip.start_file(*entry, SimpleFileOptions::default())
                    .unwrap();
                io::Write::write_all(&mut zip, bytes).unwrap();
            }
            zip.finish().unwrap();
            path
        };
        let listing = br#"{"schema_version": 6, "series": "other", "chapters":
            [{"id": "ch01", "title": null, "project": "chapters/ch01.khrproj"}]}"#;
        let no_project = write("no-project.zip", &[("other/series.json", listing)]);
        let two_folders = write(
            "two-folders.zip",
            &[
                ("other/series.json", listing),
                ("other/chapters/ch01.khrproj/state-a.khr", b""),
                ("stray/file", b""),
            ],
        );
        let renamed = write(
            "renamed.zip",
            &[
                ("renamed/series.json", listing),
                ("renamed/chapters/ch01.khrproj/state-b.khr", b""),
            ],
        );
        for zip in [no_project, two_folders, renamed] {
            assert!(restore(&library, &zip).is_err(), "{}", zip.display());
        }
        let ids = library
            .list()
            .unwrap()
            .into_iter()
            .map(|listed| listed.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, ["example-series"], "nothing was written");
    }
}
