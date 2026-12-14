//! Fork: the gallery's commands. For Settings: its switch, the sites the site readers read, signing
//! in to a site in a window of its own and who is, and signing out. They follow upstream's
//! `list_sites`, `sign_in_site`, `get_account` and `sign_out_site` in
//! `crates/koharu-desktop/src/commands/gallery.rs` at 1cc47386. For Add chapter: a site's chapters
//! for a series, and adding one to it, which re-implement upstream's `open_series` and
//! `read_chapter` there for the fork's series. For the series home: checking the site chapters it
//! adds several of at once, and linking a series to its site. For the gallery page: each site's
//! search and lists, a cover through its site's reader, and a new series from a site's, which
//! follow upstream's `search_site`, `browse_site` and `get_cover` there; its `open_series` is
//! `list_site_chapters`, which a series' page on the gallery shares with the series home.

use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context as _, anyhow, ensure};
use cfmt::series::{self, Chapter};
use koharu_extensions::{Catalog, ChapterLink, EXTENSIONS, Extension, Listing};
use parking_lot::Mutex;
use reqwest::{StatusCode, header::HeaderMap};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{
    AppHandle, Manager as _, State, WebviewUrl, WebviewWindowBuilder, WindowEvent, ipc::Channel,
};
use tauri_runtime_cef::CefRuntime;
use tokio::sync::oneshot;
use url::Url;

use super::{
    Error,
    import::{self, EncodedPage},
    series::{COVER_FORMATS, CoverBytes, add_chapter, clean, library, open_added},
};
use crate::gallery::{self, Gallery, Settings};

/// The Gallery switch, and whether this run of Koharu can sign in with it.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GalleryStatus {
    pub on: bool,
    /// Whether the sign-in windows reach the sites: Chromium reads the switch only when Koharu
    /// starts, so after turning it on this waits for a restart.
    pub online: bool,
}

#[tauri::command]
#[specta::specta]
pub(crate) fn get_gallery(gallery: State<'_, Gallery>) -> Result<GalleryStatus, Error> {
    Ok(GalleryStatus {
        on: Settings::load()?.on,
        online: gallery.online,
    })
}

#[tauri::command]
#[specta::specta]
pub(crate) fn set_gallery(gallery: State<'_, Gallery>, on: bool) -> Result<GalleryStatus, Error> {
    tracing::info!(on, "set the gallery");
    let config = Settings::config()?;
    let mut write = config.write()?;
    write.on = on;
    write.save()?;
    Ok(GalleryStatus {
        on,
        online: gallery.online,
    })
}

/// A site the site readers read.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub id: String,
    pub name: String,
    /// Whether it has a sign-in.
    pub sign_in: bool,
    /// Whether Koharu can tell who is signed in to it.
    pub names_account: bool,
    /// The lists it has besides its search.
    pub catalogs: Vec<Catalog>,
}

/// Every site the site readers read, in the order they're listed.
#[tauri::command]
#[specta::specta]
pub(crate) fn list_sites() -> Vec<Site> {
    EXTENSIONS
        .iter()
        .map(|extension| Site {
            id: extension.id().to_owned(),
            name: extension.name().to_owned(),
            sign_in: extension.sign_in().is_some(),
            names_account: extension.names_account(),
            catalogs: extension.catalogs().to_vec(),
        })
        .collect()
}

/// The page of the site `site`'s search for `query` that `next` starts.
#[tauri::command]
#[specta::specta]
pub(crate) async fn search_site(
    gallery: State<'_, Gallery>,
    site: String,
    query: String,
    next: Option<String>,
) -> Result<Listing, Error> {
    Settings::ensure_on()?;
    tracing::info!(site, "search a site");
    Ok(extension(&site)?
        .search(&gallery.http, &query, next.as_deref())
        .await?)
}

/// The page of the site `site`'s list `catalog` that `next` starts.
#[tauri::command]
#[specta::specta]
pub(crate) async fn browse_site(
    gallery: State<'_, Gallery>,
    site: String,
    catalog: Catalog,
    next: Option<String>,
) -> Result<Listing, Error> {
    Settings::ensure_on()?;
    tracing::info!(site, ?catalog, "browse a site");
    Ok(extension(&site)?
        .catalog(&gallery.http, catalog, next.as_deref())
        .await?)
}

/// The cover at `url` of the series at `series`, through its site's reader, as sites refuse it to
/// the main window's page.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_site_cover(
    gallery: State<'_, Gallery>,
    series: String,
    url: String,
) -> Result<CoverBytes, Error> {
    Settings::ensure_on()?;
    let extension = reader(&address(&series)?)?;
    Ok(CoverBytes(
        extension.cover(&gallery.http, &address(&url)?).await?,
    ))
}

/// Makes a series from a site's: `title`, its short name `id`, linked to its page at `url`, with
/// the site's cover at `cover` when it has one. The cover is kept as a picked one is, and the
/// series list sizes it as it does every cover. A cover that doesn't come leaves the series
/// without one, not unmade.
#[tauri::command]
#[specta::specta]
pub(crate) async fn create_site_series(
    gallery: State<'_, Gallery>,
    title: String,
    id: String,
    url: String,
    cover: Option<String>,
) -> Result<String, Error> {
    Settings::ensure_on()?;
    let url = address(&url)?;
    let extension = reader(&url)?;
    let title = clean(Some(title)).context("the series needs a title")?;
    let id = id.trim().to_owned();
    tracing::info!(extension = extension.id(), "make a series from a site's");
    let mut made = series::Series::new(&id, Some(title));
    made.site_url = Some(url.to_string());
    let library = library()?;
    library.create(&made)?;
    if let Some(cover) = cover
        && let Err(error) = site_cover(&gallery.http, extension, &library, &id, &cover).await
    {
        tracing::warn!(%error, "the new series has no cover");
    }
    Ok(id)
}

/// Downloads a site's cover and makes it the series' cover.
async fn site_cover(
    http: &reqwest::Client,
    extension: &dyn Extension,
    library: &series::Library,
    id: &str,
    cover: &str,
) -> anyhow::Result<()> {
    let bytes = extension.cover(http, &address(cover)?).await?;
    let format = image::guess_format(&bytes)
        .ok()
        .and_then(|format| format.extensions_str().first().copied())
        .filter(|format| COVER_FORMATS.contains(format))
        .context("the site's cover isn't an image Koharu reads")?;
    let file = tempfile::Builder::new()
        .suffix(&format!(".{format}"))
        .tempfile()?;
    std::fs::write(file.path(), &bytes)?;
    library.set_cover(id, file.path())?;
    Ok(())
}

/// Opens the sign-in page of the site `site` in a window of its own, and answers once the user
/// closes it, signed in or not; while it's open, another call brings it forward and answers at
/// once.
#[tauri::command]
#[specta::specta]
pub(crate) async fn sign_in_site(
    handle: AppHandle<CefRuntime>,
    gallery: State<'_, Gallery>,
    site: String,
) -> Result<(), Error> {
    Settings::ensure_on()?;
    if !gallery.online {
        return Err(anyhow::anyhow!(
            "Restart Koharu to sign in: the sites open from the next start"
        )
        .into());
    }
    let extension = extension(&site)?;
    tracing::info!(extension = extension.id(), "sign in to a site");
    let page = extension
        .sign_in()
        .with_context(|| format!("{} has no sign-in", extension.name()))?;
    site_window(
        &handle,
        window(extension),
        Url::parse(page)?,
        extension.name().to_owned(),
    )
    .await?;
    Ok(())
}

/// Opens `url` in a window of its own labelled `label`, and answers once the user closes it;
/// while it's open, another call brings it forward and answers at once.
async fn site_window(
    handle: &AppHandle<CefRuntime>,
    label: String,
    url: Url,
    title: String,
) -> anyhow::Result<()> {
    if let Some(window) = handle.get_webview_window(&label) {
        return Ok(window.set_focus()?);
    }
    let window = WebviewWindowBuilder::new(handle, label, WebviewUrl::External(url))
        .title(title)
        .inner_size(480.0, 720.0)
        .center()
        .build()?;
    let (closed, closing) = oneshot::channel();
    let closed = Mutex::new(Some(closed));
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed)
            && let Some(closed) = closed.lock().take()
        {
            // A caller that stopped waiting has no one to tell.
            let _ = closed.send(());
        }
    });
    // The window dropping its handler unsent went as well.
    let _ = closing.await;
    Ok(())
}

/// Closes the site's sign-in window, which answers its `sign_in_site`. Fork: Settings' Cancel;
/// upstream's page has none.
#[tauri::command]
#[specta::specta]
pub(crate) fn close_sign_in(handle: AppHandle<CefRuntime>, site: String) -> Result<(), Error> {
    if let Some(window) = handle.get_webview_window(&window(extension(&site)?)) {
        window.close()?;
    }
    Ok(())
}

/// The name of the account signed in to the site `site`, `None` when no one is, or when the site
/// can't name it (see `names_account`).
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_account(
    gallery: State<'_, Gallery>,
    site: String,
) -> Result<Option<String>, Error> {
    Settings::ensure_on()?;
    Ok(extension(&site)?.account(&gallery.http).await?)
}

/// Forgets the site's sign-in. It only clears the browser's cookies, so no site is asked.
#[tauri::command]
#[specta::specta]
pub(crate) async fn sign_out_site(
    handle: AppHandle<CefRuntime>,
    site: String,
) -> Result<(), Error> {
    let extension = extension(&site)?;
    tracing::info!(extension = extension.id(), "sign out of a site");
    if let Some(window) = handle.get_webview_window(&window(extension)) {
        window.close()?;
    }
    Ok(gallery::sign_out(&handle, extension).await?)
}

/// What a site answers when asked for its chapters.
#[derive(Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SiteListing {
    Listed(SiteChapters),
    /// The site wants a robot check before it answers. Passed in a window of Koharu's own, with
    /// `open_site_check`, its requests then carry the check's cookie.
    RobotCheck {
        site: String,
    },
}

/// A site's chapters, as Add chapter and the series home list them for a series.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SiteChapters {
    /// The site's name.
    pub site: String,
    /// The series' title and cover address on the site, when it lists a series there.
    pub title: Option<String>,
    pub cover: Option<String>,
    /// Whether the site lists a series' chapters at the address, so the series can be linked to
    /// it. At a chapter's page where it lists no series, the chapter is listed alone.
    pub series: bool,
    /// The listed chapter's address, when the address is a chapter's.
    pub pasted: Option<String>,
    /// In the site's order.
    pub chapters: Vec<SiteChapter>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SiteChapter {
    pub title: String,
    pub url: String,
    /// Paid and not bought, or otherwise not readable by the signed-in user.
    pub locked: bool,
    /// The chapter ID its title gives, empty when the title has no number.
    pub id: String,
}

/// The chapters the site at `url` lists: at a series' page, or at a chapter's, where most sites
/// list its series too. Each address is written as a chapter's `site_url` is, so the window can
/// match them to the series' chapters, which it does itself: the site's list is kept for a while,
/// and the series can change meanwhile.
#[tauri::command]
#[specta::specta]
pub(crate) async fn list_site_chapters(
    gallery: State<'_, Gallery>,
    url: String,
) -> Result<SiteListing, Error> {
    Settings::ensure_on()?;
    let url = address(&url)?;
    let extension = reader(&url)?;
    tracing::info!(extension = extension.id(), "list a site's chapters");
    let (listed, about) = match extension.series(&gallery.http, &url).await {
        Ok(listed) => (listed.chapters, Some((listed.title, listed.cover))),
        Err(error) => match extension.chapter(&gallery.http, &url).await {
            Ok(chapter) => {
                let alone = ChapterLink {
                    title: chapter.title,
                    url: url.to_string(),
                    locked: false,
                };
                (vec![alone], None)
            }
            Err(_) if robot_check(&gallery.http, &url).await => {
                tracing::info!(extension = extension.id(), "a site wants a robot check");
                return Ok(SiteListing::RobotCheck {
                    site: extension.name().to_owned(),
                });
            }
            // The series' error, since the address is read as a series' first.
            Err(_) => {
                return Err(error
                    .context(format!("{} listed no chapters there", extension.name()))
                    .into());
            }
        },
    };
    let chapters = listed
        .into_iter()
        .map(|link| {
            let url = address(&link.url).map_or(link.url, |parsed| parsed.to_string());
            SiteChapter {
                id: series::chapter_id_from_name(&link.title).unwrap_or_default(),
                title: link.title,
                locked: link.locked,
                url,
            }
        })
        .collect::<Vec<_>>();
    let pasted = chapters
        .iter()
        .find(|chapter| chapter.url == url.as_str())
        .map(|chapter| chapter.url.clone());
    let series = about.is_some();
    let (title, cover) = about.unzip();
    Ok(SiteListing::Listed(SiteChapters {
        site: extension.name().to_owned(),
        title,
        cover: cover.flatten(),
        series,
        pasted,
        chapters,
    }))
}

/// Opens the site's page at `url` in a window of its own, where the user passes its robot check,
/// and answers once they close it. The check's cookie is then in the browser's profile, which
/// every site request reads. Fork: upstream has no robot check.
#[tauri::command]
#[specta::specta]
pub(crate) async fn open_site_check(
    handle: AppHandle<CefRuntime>,
    gallery: State<'_, Gallery>,
    url: String,
) -> Result<(), Error> {
    Settings::ensure_on()?;
    if !gallery.online {
        return Err(anyhow!(
            "Restart Koharu to open the check: the sites open from the next start"
        )
        .into());
    }
    let url = address(&url)?;
    let extension = reader(&url)?;
    tracing::info!(extension = extension.id(), "open a site's robot check");
    site_window(
        &handle,
        format!("check-{}", extension.id()),
        url,
        format!("{}: robot check", extension.name()),
    )
    .await?;
    Ok(())
}

/// Whether the page at `url` answers with a robot check, asked once a site reader's request has
/// failed. The readers ask the sites' APIs, whose refusals say little, so the page a person would
/// open is asked instead.
async fn robot_check(http: &reqwest::Client, url: &Url) -> bool {
    let Ok(response) = http.get(url.clone()).send().await else {
        return false;
    };
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.text().await.unwrap_or_default();
    is_robot_check(status, &headers, &body)
}

/// Whether a reply is a robot check: Cloudflare's challenge, or AWS WAF's CAPTCHA or challenge.
fn is_robot_check(status: StatusCode, headers: &HeaderMap, body: &str) -> bool {
    let header = |name: &str, values: &[&str]| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                values
                    .iter()
                    .any(|wanted| value.eq_ignore_ascii_case(wanted))
            })
    };
    if header("cf-mitigated", &["challenge"])
        || header("x-amzn-waf-action", &["captcha", "challenge"])
    {
        return true;
    }
    // Challenge pages served without those headers are known by their scripts.
    matches!(status.as_u16(), 202 | 403 | 405 | 429 | 503)
        && [
            "/cdn-cgi/challenge-platform/",
            "window._cf_chl_opt",
            "AwsWafIntegration",
        ]
        .iter()
        .any(|marker| body.contains(marker))
}

/// How far a site chapter's download is, which `add_site_chapter` tells as it goes.
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SitePages {
    pub done: u32,
    pub total: u32,
}

/// The Stop of the chapter that's downloading, while one is.
static DOWNLOADING: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

/// The one download slot, freed when it's dropped. It keeps the computer awake while it's held.
struct Downloading(Arc<AtomicBool>, koharu_runtime::Awake);

impl Downloading {
    fn take() -> anyhow::Result<Self> {
        let mut slot = DOWNLOADING.lock();
        ensure!(slot.is_none(), "another chapter is downloading");
        let stop = Arc::new(AtomicBool::new(false));
        *slot = Some(Arc::clone(&stop));
        Ok(Self(stop, koharu_runtime::keep_awake()))
    }

    fn stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

impl Drop for Downloading {
    fn drop(&mut self) {
        DOWNLOADING.lock().take();
    }
}

/// Downloads the chapter at `url` and adds it to the series `series` as `chapter`, with its site
/// address, then opens it when `open` says so: Add chapter opens it, and the series home's site
/// chapters add one after another without. `link`, when given, is the series' page on the site,
/// which the series is linked to once the chapter is in. `on_pages` hears each page as it comes
/// in.
///
/// Every page is downloaded before anything is made, and the chapter is then made through Add
/// chapter's own path. Fork: upstream opens the project first and adds each page as it arrives,
/// so a page that fails leaves a part-made project. A series' chapter is never part-made: a
/// failure or a Stop leaves the series as it was, as a failed batch chapter is taken back out.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn add_site_chapter(
    handle: AppHandle<CefRuntime>,
    gallery: State<'_, Gallery>,
    series: String,
    chapter: String,
    title: Option<String>,
    url: String,
    link: Option<String>,
    open: bool,
    on_pages: Channel<SitePages>,
) -> Result<(), Error> {
    Settings::ensure_on()?;
    let url = address(&url)?;
    let extension = reader(&url)?;
    let link = link
        .map(|link| {
            let link = address(&link)?;
            reader(&link)?;
            Ok::<_, anyhow::Error>(link.to_string())
        })
        .transpose()?;
    let library = library()?;
    let loaded = library.load(&series)?;
    let id = chapter.trim().to_owned();
    if let Some(added) = added(&loaded, url.as_str()) {
        return Err(anyhow!("This is {}, already in the series", added.id).into());
    }
    // Checked before the download, so a taken ID doesn't cost one.
    library.new_project_path(&loaded, &id)?;
    let downloading = Downloading::take()?;
    tracing::info!(extension = extension.id(), chapter = %id, "add a site chapter");

    let read = extension.chapter(&gallery.http, &url).await?;
    let total = u32::try_from(read.pages.len())?;
    if total == 0 {
        return Err(anyhow!("{} has no pages on {}", read.title, extension.name()).into());
    }
    let _ = on_pages.send(SitePages { done: 0, total });
    let mut encoded = Vec::with_capacity(read.pages.len());
    // One page at a time, in order, as upstream's `load` asks the site.
    for (done, page) in (1..).zip(&read.pages) {
        if downloading.stopped() {
            return Err(anyhow!("Stopped at page {done} of {total}. Nothing was made").into());
        }
        let bytes = extension.page(&gallery.http, page).await.with_context(|| {
            format!(
                "{} stopped answering at page {done} of {total}. Nothing was made",
                extension.name()
            )
        })?;
        let format = image::guess_format(&bytes)
            .ok()
            .and_then(|format| format.extensions_str().first().copied())
            .unwrap_or("img");
        encoded.push(EncodedPage {
            name: format!("{done:03}.{format}"),
            bytes,
        });
        let _ = on_pages.send(SitePages { done, total });
    }
    let site = extension.name();
    let pages = tokio_rayon::spawn(move || import::decode_all(site, encoded)).await?;

    let chapter = Chapter {
        id,
        title: clean(title),
        project: String::new(),
        site_url: Some(url.to_string()),
    };
    let (chapter, project) = add_chapter(&library, &series, chapter, pages).await?;
    drop(downloading);
    if let Some(link) = link {
        // The chapter is in by now, so a link that fails to save doesn't take it back out.
        let linked = library.update(&series, |series| {
            series.site_url = Some(link);
            Ok(())
        });
        if let Err(error) = linked {
            tracing::warn!(%error, "the series wasn't linked to its site");
        }
    }
    if open {
        open_added(&handle, &series, &chapter, project).await?;
    }
    Ok(())
}

/// A site chapter the series home would add, with the ID the user gave it.
#[derive(Deserialize, Type)]
pub struct SiteAdd {
    pub id: String,
    pub url: String,
}

/// Checks every chapter the series home would add from the series' site before any is made: each
/// ID is free and in the list once, and no chapter is in the series already. The chapters are
/// then added one at a time with `add_site_chapter`, so a chapter that fails can be tried again
/// alone while the rest go on.
#[tauri::command]
#[specta::specta]
pub(crate) fn check_site_chapters(series: String, chapters: Vec<SiteAdd>) -> Result<(), Error> {
    Settings::ensure_on()?;
    let library = library()?;
    let loaded = library.load(&series)?;
    let mut ids = BTreeSet::new();
    for chapter in &chapters {
        let id = chapter.id.trim();
        if id.is_empty() {
            return Err(anyhow!("Every chapter needs an ID").into());
        }
        if !ids.insert(id) {
            return Err(anyhow!("{id} is in the list twice").into());
        }
        let url = address(&chapter.url)?;
        if let Some(added) = added(&loaded, url.as_str()) {
            return Err(anyhow!("{id} is {}, already in the series", added.id).into());
        }
        library.new_project_path(&loaded, id)?;
    }
    Ok(())
}

/// A series' chapter and the site chapter it is, as linking matches them.
#[derive(Deserialize, Type)]
pub struct SiteMatch {
    pub chapter: String,
    pub url: String,
}

/// Links the series to its page on a site at `url`, and gives each matched chapter that site
/// chapter's address, so the series home knows which of the site's chapters it has. With no
/// `url`, the link is removed and the chapters keep their addresses, so linking again matches
/// them as they were.
#[tauri::command]
#[specta::specta]
pub(crate) fn link_series_site(
    series: String,
    url: Option<String>,
    matches: Vec<SiteMatch>,
) -> Result<(), Error> {
    let url = url
        .map(|url| {
            Settings::ensure_on()?;
            let url = address(&url)?;
            reader(&url)?;
            Ok::<_, anyhow::Error>(url.to_string())
        })
        .transpose()?;
    let matches = matches
        .into_iter()
        .map(|matched| Ok((matched.chapter, address(&matched.url)?.to_string())))
        .collect::<anyhow::Result<Vec<_>>>()?;
    tracing::info!(
        linked = url.is_some(),
        matched = matches.len(),
        "link a series to a site"
    );
    library()?.update(&series, |series| {
        for (id, url) in matches {
            if let Some(other) = series
                .chapters
                .iter()
                .find(|chapter| chapter.id != id && chapter.site_url.as_deref() == Some(&url))
            {
                return Err(anyhow!("{} is that chapter on the site already", other.id));
            }
            let chapter = series
                .chapters
                .iter_mut()
                .find(|chapter| chapter.id == id)
                .with_context(|| format!("{id} isn't in the series"))?;
            chapter.site_url = Some(url);
        }
        series.site_url = url;
        Ok(())
    })?;
    Ok(())
}

/// The name of the site the series is linked to, for the series list. None when it isn't, or
/// when no site reader reads the address.
pub(super) fn site_name(series: &series::Series) -> Option<String> {
    let url = Url::parse(series.site_url.as_deref()?).ok()?;
    Some(koharu_extensions::find(&url)?.name().to_owned())
}

/// Stops the chapter that's downloading before its next page. Nothing happens when none is.
#[tauri::command]
#[specta::specta]
pub(crate) fn stop_site_chapter() {
    if let Some(stop) = DOWNLOADING.lock().as_ref() {
        stop.store(true, Ordering::Relaxed);
    }
}

/// The series' chapter added from `url`.
fn added<'a>(series: &'a series::Series, url: &str) -> Option<&'a Chapter> {
    series
        .chapters
        .iter()
        .find(|chapter| chapter.site_url.as_deref() == Some(url))
}

/// `text` as an address, written as every address is compared: pasted, listed or saved.
fn address(text: &str) -> anyhow::Result<Url> {
    Url::parse(text.trim()).with_context(|| format!("{:?} isn't a link", text.trim()))
}

/// The site reader that reads `url`.
fn reader(url: &Url) -> anyhow::Result<&'static dyn Extension> {
    koharu_extensions::find(url).with_context(|| {
        format!(
            "Koharu reads no site at {}",
            url.host_str().unwrap_or_default()
        )
    })
}

/// The label of the site's sign-in window.
fn window(extension: &dyn Extension) -> String {
    format!("sign-in-{}", extension.id())
}

/// The site reader `id`.
fn extension(id: &str) -> anyhow::Result<&'static dyn Extension> {
    EXTENSIONS
        .iter()
        .copied()
        .find(|extension| extension.id() == id)
        .with_context(|| format!("no site reader is {id}"))
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;

    use super::*;

    fn headers(name: &'static str, value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_static(value));
        headers
    }

    #[test]
    fn robot_checks() {
        let challenge = headers("cf-mitigated", "challenge");
        assert!(is_robot_check(StatusCode::FORBIDDEN, &challenge, ""));
        let captcha = headers("x-amzn-waf-action", "captcha");
        assert!(is_robot_check(StatusCode::ACCEPTED, &captcha, ""));
        let page = r#"<script src="/cdn-cgi/challenge-platform/h/b/orchestrate/jsch/v1"></script>"#;
        let unavailable = StatusCode::SERVICE_UNAVAILABLE;
        assert!(is_robot_check(unavailable, &HeaderMap::new(), page));
    }

    #[test]
    fn refusals_that_are_not_robot_checks() {
        let none = HeaderMap::new();
        assert!(!is_robot_check(StatusCode::NOT_FOUND, &none, "Not found"));
        assert!(!is_robot_check(StatusCode::FORBIDDEN, &none, "Forbidden"));
        // A page that answered, though it names the script.
        assert!(!is_robot_check(
            StatusCode::OK,
            &none,
            "/cdn-cgi/challenge-platform/"
        ))
    }
}
