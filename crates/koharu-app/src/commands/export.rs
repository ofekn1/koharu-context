//! A series chapter's export: the series home's *Export*, and *File → Export* for an
//! open series chapter, both through upstream's export (`output::write_export`), to the chapter's
//! fixed place in the series folder (`cfmt::export`). Each records the revision it exported, which
//! the series home's *Exported* reads.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use cfmt::{
    export::{self, Kind},
    series::{Chapter, Library, Series},
};
use image::{
    ExtendedColorType, ImageEncoder as _, RgbImage, RgbaImage, buffer::ConvertBuffer as _,
    codecs::jpeg::JpegEncoder, codecs::webp::WebPEncoder,
};
use koharu_desktop::Desktop;
use koharu_scene::Snapshot;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use super::{
    Error, chapter,
    output::{ExportFormat, write_export},
    project::CurrentProject,
    series,
};

/// What each page is written as, in a CBZ or a folder of pages. A PSD export ignores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PageFormat {
    Png,
    /// Quality 90.
    Jpeg,
    /// Lossless, the only WebP the `image` crate writes.
    Webp,
}

impl PageFormat {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }
}

const JPEG_QUALITY: u8 = 90;

/// A page as JPEG or WebP. PNG stays upstream's own encoder, in `output.rs`.
pub(crate) fn encode(image: &RgbaImage, format: PageFormat) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    match format {
        PageFormat::Png => anyhow::bail!("PNG pages are upstream's encoder's"),
        PageFormat::Jpeg => {
            // A page's pixels are opaque, so its alpha has nothing to keep.
            let rgb: RgbImage = image.convert();
            JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY).write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                ExtendedColorType::Rgb8,
            )?;
        }
        PageFormat::Webp => WebPEncoder::new_lossless(&mut bytes).write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgba8,
        )?,
    }
    Ok(bytes)
}

/// Whether the series home opened this project as a chapter, so *File → Export* sends it to its
/// fixed place.
pub(crate) fn is_series_chapter(snapshot: &Snapshot) -> bool {
    chapter::chapter_of(snapshot.project_id()).is_some()
}

/// *File → Export* for the open series chapter: PNG pages, PSDs, or a CBZ of PNG pages, as
/// upstream's menu offers them.
pub(crate) async fn export_open(
    desktop: &Desktop,
    snapshot: &Snapshot,
    format: ExportFormat,
) -> Result<PathBuf> {
    let (series, chapter) =
        chapter::chapter_of(snapshot.project_id()).context("the project isn't a series chapter")?;
    let library = series::library()?;
    let series = library.load(&series)?;
    let chapter = series.chapter(&chapter)?.clone();
    export_chapter(
        desktop,
        &library,
        &series,
        &chapter,
        snapshot,
        format,
        PageFormat::Png,
    )
    .await
}

async fn export_chapter(
    desktop: &Desktop,
    library: &Library,
    series: &Series,
    chapter: &Chapter,
    snapshot: &Snapshot,
    format: ExportFormat,
    pages: PageFormat,
) -> Result<PathBuf> {
    let kind = match format {
        ExportFormat::Cbz => Kind::Cbz,
        ExportFormat::Png => Kind::Pages,
        ExportFormat::Psd => Kind::Psd,
    };
    let place = export::place(library, &series.series, &chapter.id, kind)?;
    let folder = place.parent().context("an export has no folder")?;
    std::fs::create_dir_all(folder)
        .with_context(|| format!("failed to make {}", folder.display()))?;
    if kind == Kind::Cbz {
        // Upstream's CBZ is written beside its place and moved in at the end.
        let comic_info = export::comic_info(series, chapter, snapshot.pages().len());
        write_export(desktop, snapshot, format, pages, &place, Some(comic_info)).await?;
    } else {
        // A folder is made beside its place and swapped in, so a page the chapter no longer has
        // doesn't stay from the last export.
        let fresh = tempfile::Builder::new()
            .prefix(".export-")
            .tempdir_in(folder)?;
        write_export(desktop, snapshot, format, pages, fresh.path(), None).await?;
        if place.exists() {
            std::fs::remove_dir_all(&place)
                .with_context(|| format!("failed to replace {}", place.display()))?;
        }
        std::fs::rename(fresh.keep(), &place)
            .with_context(|| format!("failed to write {}", place.display()))?;
    }
    export::record(
        library,
        &series.series,
        &chapter.id,
        snapshot.revision().get(),
        &place,
    )?;
    Ok(place)
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct ChapterExport {
    pub chapter: String,
    /// Where it went, when it did.
    pub path: Option<String>,
    pub error: Option<String>,
}

/// Exports each chapter to its fixed place, one at a time, without opening it in the window. A
/// chapter that fails doesn't stop the rest: each says how it went.
#[tauri::command]
#[specta::specta]
pub(crate) async fn export_series_chapters(
    series: String,
    chapters: Vec<String>,
    format: ExportFormat,
    pages: PageFormat,
    project: State<'_, CurrentProject>,
    desktop: State<'_, Desktop>,
) -> std::result::Result<Vec<ChapterExport>, Error> {
    let library = series::library()?;
    let loaded = library.load(&series)?;
    let mut exports = Vec::new();
    for id in chapters {
        let exported = async {
            let chapter = loaded.chapter(&id)?;
            // The open chapter holds its project's lock, so it's exported from the editor's
            // snapshot, as the series home reads it.
            let open = {
                let project = project.project.lock().await;
                project.as_ref().and_then(|project| {
                    let (open_series, open_chapter) =
                        chapter::chapter_of(project.session.project_id())?;
                    (open_series == series && open_chapter == id).then(|| project.snapshot())
                })
            };
            match open {
                Some(snapshot) => {
                    export_chapter(
                        &desktop, &library, &loaded, chapter, &snapshot, format, pages,
                    )
                    .await
                }
                None => {
                    let path = library.project_path(&loaded, chapter)?;
                    // Held until the export ends, so the project's blobs stay readable.
                    let session = koharu_scene::Session::open(&path)
                        .await
                        .with_context(|| format!("failed to open {}", path.display()))?;
                    export_chapter(
                        &desktop,
                        &library,
                        &loaded,
                        chapter,
                        &session.snapshot(),
                        format,
                        pages,
                    )
                    .await
                }
            }
        }
        .await;
        exports.push(match exported {
            Ok(path) => ChapterExport {
                chapter: id,
                path: Some(path.display().to_string()),
                error: None,
            },
            Err(error) => {
                tracing::warn!(chapter = %id, error = %format!("{error:#}"), "a chapter's export failed");
                ChapterExport {
                    chapter: id,
                    path: None,
                    error: Some(format!("{error:#}")),
                }
            }
        });
    }
    Ok(exports)
}
