//! `cargo run -p cfmt --bin export-labels -- <series folder> <chapter> [--pages <folder>]`: a
//! chapter's labels for the harness ([`cfmt::labels`]), outside the app. Send exports them too,
//! before every Send; this is for a chapter sent before that, or tagged again since. `--pages`
//! also writes the page images, numbered as the labels number the pages. Koharu locks an open
//! project, so the chapter has to be closed in the fork first.

use std::path::PathBuf;

use anyhow::{Context as _, Result, bail};
use cfmt::{labels, series::Library};
use koharu_scene::Session;

#[tokio::main]
async fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let (dir, chapter, pages) = match args.as_slice() {
        [dir, chapter] => (dir, chapter, None),
        [dir, chapter, flag, pages] if flag == "--pages" => (dir, chapter, Some(pages)),
        _ => bail!("usage: export-labels <series folder> <chapter> [--pages <folder>]"),
    };
    let dir = PathBuf::from(dir);
    let (Some(root), Some(id)) = (dir.parent(), dir.file_name().and_then(|id| id.to_str())) else {
        bail!("{} isn't a series folder", dir.display());
    };
    let library = Library::new(root.to_owned());
    let series = library.load(id)?;
    let project = library.project_path(&series, series.chapter(chapter)?)?;
    let session = Session::open(&project).await.with_context(|| {
        format!(
            "failed to open {}: is the chapter open in the fork?",
            project.display()
        )
    })?;
    let snapshot = session.snapshot();
    let path = labels::save(
        &library.dir(id)?,
        &labels::export(&snapshot, &series.series, chapter)?,
    )?;
    println!("{}", path.display());
    if let Some(pages) = pages {
        let pages = PathBuf::from(pages);
        let written = labels::save_pages(&snapshot, &pages).await?;
        println!("{} pages in {}", written.len(), pages.display());
    }
    Ok(())
}
