//! Square Enix's ガンガンONLINE, from the JSON each of its pages carries in
//! `#__NEXT_DATA__`: its ongoing series, a series' chapters, and a chapter's
//! pages, which it serves as they are. Its search page holds every series
//! and filters them in the browser, so a search does the same here.
//!
//! The site keeps a series' first chapters and its newest one free, the
//! newest for a week or two. Then the chapter is read in the site's app,
//! as is the next one before its day.

use anyhow::{Context as _, Result, ensure};
use futures::future::BoxFuture;
use reqwest::Client;
use scraper::{Html, Selector};
use serde::{Deserialize, de::DeserializeOwned};
use url::Url;

use crate::{
    Catalog, Chapter, ChapterLink, Extension, Listing, PageSide, ReadingDirection, Series,
    SeriesLink, text,
};

const SITE: &str = "https://www.ganganonline.com/";
/// The heading of a list's prose novels, which have no pages to read.
const NOVELS: &str = "ノベル";

pub struct GanganOnline;

/// What a page carries in its `#__NEXT_DATA__`.
#[derive(Deserialize)]
struct NextData<T> {
    props: Props<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Props<T> {
    page_props: PageProps<T>,
}

#[derive(Deserialize)]
struct PageProps<T> {
    data: Option<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ongoing {
    title_sections: Vec<Section>,
}

#[derive(Deserialize)]
struct Section {
    header: String,
    titles: Vec<Title>,
}

/// A series as the ongoing list gives it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Title {
    title_id: u32,
    header: String,
    image_url: Option<String>,
}

/// Every series, by the row of the kana table its name starts in.
#[derive(Deserialize)]
struct Everything {
    sections: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    title_links: Vec<TitleLink>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TitleLink {
    title_id: u32,
    name: String,
    #[serde(default)]
    author: String,
    image_url: Option<String>,
}

/// A series' page. The site answers an unknown series with its front page,
/// which has no `default`.
#[derive(Deserialize)]
struct Detail {
    default: Option<Work>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Work {
    title_name: String,
    image_url: Option<String>,
    /// The newest first.
    #[serde(default)]
    chapters: Vec<Listed>,
}

/// A chapter in its series' list.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    /// None when the next chapter has no day yet.
    id: Option<u32>,
    /// None for a chapter that's free to read now.
    status: Option<u8>,
    /// Its number, or the day it comes out when it hasn't yet.
    #[serde(default)]
    main_text: String,
    /// Its name if it has one, or its number too when it hasn't come out.
    #[serde(default)]
    sub_text: String,
    /// A prose chapter's address.
    novel_url: Option<String>,
}

/// A `Listed` chapter that hasn't come out on the site.
const UPCOMING: u8 = 3;

/// A chapter's page. The site answers a chapter that isn't free with its
/// series' page, which has no `pages`, or with no data at all.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Viewer {
    pages: Option<Vec<ViewerPage>>,
    #[serde(default)]
    chapter_name: String,
    title_name: Option<String>,
    /// Whether the viewer puts a blank page before the first, which leaves
    /// it on a spread's left side.
    #[serde(default)]
    if_left_start: bool,
}

/// A page: its `image`, or a `linkImage`, which is an ad.
#[derive(Deserialize)]
struct ViewerPage {
    image: Option<Image>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Image {
    image_url: String,
}

impl Extension for GanganOnline {
    fn id(&self) -> &'static str {
        "gangan-online"
    }

    fn name(&self) -> &'static str {
        "ガンガンONLINE"
    }

    fn reads(&self, url: &Url) -> bool {
        url.scheme() == "https" && url.host_str() == Some("www.ganganonline.com")
    }

    fn search<'a>(
        &'a self,
        http: &'a Client,
        query: &'a str,
        _next: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Listing>> {
        Box::pin(async move {
            let everything: Everything = data(http, &Url::parse(SITE)?.join("search")?).await?;
            let series = everything
                .sections
                .into_iter()
                .flat_map(|row| row.title_links)
                .filter(|title| matches(title, query))
                .map(|title| link(title.title_id, title.name, title.image_url))
                .collect::<Result<_>>()?;
            Ok(Listing { series, next: None })
        })
    }

    fn catalogs(&self) -> &'static [Catalog] {
        &[Catalog::Ongoing]
    }

    fn catalog<'a>(
        &'a self,
        http: &'a Client,
        catalog: Catalog,
        _next: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Listing>> {
        Box::pin(async move {
            ensure!(
                catalog == Catalog::Ongoing,
                "{} has no {catalog:?} catalog",
                self.name()
            );
            // The site sorts it by the day a series was updated, the latest
            // first.
            let ongoing: Ongoing = data(http, &Url::parse(SITE)?.join("rensai")?).await?;
            let series = ongoing
                .title_sections
                .into_iter()
                .filter(|section| section.header != NOVELS)
                .flat_map(|section| section.titles)
                .map(|title| link(title.title_id, title.header, title.image_url))
                .collect::<Result<_>>()?;
            Ok(Listing { series, next: None })
        })
    }

    fn series<'a>(&'a self, http: &'a Client, url: &'a Url) -> BoxFuture<'a, Result<Series>> {
        Box::pin(async move {
            let id = title_id(url).with_context(|| format!("{url} isn't a series"))?;
            let detail: Detail = data(http, &title_url(id)?).await?;
            let work = detail
                .default
                .with_context(|| format!("{} has no series at {url}", self.name()))?;
            Ok(Series {
                title: work.title_name,
                cover: work.image_url.map(|image| absolute(&image)).transpose()?,
                chapters: chapters(id, work.chapters),
            })
        })
    }

    fn chapter<'a>(&'a self, http: &'a Client, url: &'a Url) -> BoxFuture<'a, Result<Chapter>> {
        Box::pin(async move {
            let locked = || format!("{url} isn't free to read on {}", self.name());
            let viewer: Viewer = parse(&text(http, url).await?)?.with_context(locked)?;
            let pages = viewer
                .pages
                .with_context(locked)?
                .into_iter()
                .filter_map(|page| page.image)
                .map(|image| absolute(&image.image_url))
                .collect::<Result<_>>()?;
            Ok(Chapter {
                title: viewer.chapter_name,
                series: viewer.title_name,
                direction: Some(ReadingDirection::Rtl),
                first_page: Some(if viewer.if_left_start {
                    PageSide::Left
                } else {
                    PageSide::Right
                }),
                pages,
            })
        })
    }

    fn page<'a>(&'a self, http: &'a Client, page: &'a str) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(async move {
            let response = http.get(page).send().await?.error_for_status()?;
            Ok(response.bytes().await?.to_vec())
        })
    }
}

/// Whether a series' name or author has every word of a search.
fn matches(title: &TitleLink, query: &str) -> bool {
    let name = title.name.to_lowercase();
    let author = title.author.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| name.contains(word) || author.contains(word))
}

/// A series' chapters as the site lists them, the oldest first and without
/// prose ones or a next one with no day yet.
fn chapters(title: u32, listed: Vec<Listed>) -> Vec<ChapterLink> {
    listed
        .into_iter()
        .rev()
        .filter(|chapter| chapter.novel_url.is_none())
        .filter_map(|chapter| {
            let id = chapter.id?;
            // Before a chapter comes out, its number is where its name goes.
            let title_text = if chapter.status == Some(UPCOMING) {
                chapter.sub_text.trim().to_owned()
            } else {
                format!("{} {}", chapter.main_text.trim(), chapter.sub_text.trim())
                    .trim()
                    .to_owned()
            };
            Some(ChapterLink {
                title: title_text,
                url: format!("{SITE}title/{title}/chapter/{id}"),
                locked: chapter.status.is_some(),
            })
        })
        .collect()
}

/// The series an address is of, or is a chapter of.
fn title_id(url: &Url) -> Option<u32> {
    let mut path = url.path_segments()?;
    (path.next()? == "title").then_some(())?;
    path.next()?.parse().ok()
}

fn title_url(id: u32) -> Result<Url> {
    Ok(Url::parse(SITE)?.join(&format!("title/{id}"))?)
}

fn link(id: u32, title: String, image: Option<String>) -> Result<SeriesLink> {
    Ok(SeriesLink {
        title,
        url: title_url(id)?.to_string(),
        cover: image.map(|image| absolute(&image)).transpose()?,
    })
}

/// The site gives its images' addresses from its root.
fn absolute(path: &str) -> Result<String> {
    Ok(Url::parse(SITE)?.join(path)?.to_string())
}

/// The data the page at `url` carries.
async fn data<T: DeserializeOwned>(http: &Client, url: &Url) -> Result<T> {
    parse(&text(http, url).await?)?.with_context(|| format!("{url} has no data"))
}

fn parse<T: DeserializeOwned>(html: &str) -> Result<Option<T>> {
    let page = Html::parse_document(html);
    let script = page
        .select(&Selector::parse("script#__NEXT_DATA__").expect("a valid selector"))
        .next()
        .context("no __NEXT_DATA__")?
        .inner_html();
    let next: NextData<T> = serde_json::from_str(&script)?;
    Ok(next.props.page_props.data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(data: &str) -> String {
        format!(
            r#"<html><script id="__NEXT_DATA__" type="application/json">{{"props":{{"pageProps":{{"data":{data}}}}}}}</script></html>"#
        )
    }

    #[test]
    fn reads_only_its_own_https_addresses() {
        let reads = |url| GanganOnline.reads(&Url::parse(url).expect("a valid address"));
        assert!(reads("https://www.ganganonline.com/title/1"));
        assert!(reads("https://www.ganganonline.com/title/1/chapter/2"));
        assert!(!reads("http://www.ganganonline.com/title/1"));
        assert!(!reads("https://not-ganganonline.com/title/1"));
    }

    #[test]
    fn title_id_reads_a_series_and_its_chapters_addresses() {
        let id = |url| title_id(&Url::parse(url).expect("a valid address"));
        assert_eq!(id("https://www.ganganonline.com/title/12"), Some(12));
        assert_eq!(
            id("https://www.ganganonline.com/title/12/chapter/3"),
            Some(12)
        );
        assert_eq!(id("https://www.ganganonline.com/rensai"), None);
        assert_eq!(id("https://www.ganganonline.com/"), None);
    }

    /// The newest first: one with no day, one to come, a free one, one whose
    /// free days are over, a prose one, and the first.
    #[test]
    fn chapters_come_oldest_first_and_locked_unless_free() {
        let html = page(
            r#"{"default":{"titleName":"Name &amp; \"Name\"","chapters":[
            {"status":1,"mainText":"次回更新：未定"},
            {"id":5,"status":3,"mainText":"次回更新：1月7日","subText":"第3話-2 "},
            {"id":4,"mainText":"第3話-1","subText":"Part","publishingPeriod":"2026.12.24〜2027.01.06"},
            {"id":3,"status":2,"mainText":"第2話"},
            {"id":2,"mainText":"第一回","novelUrl":"/title/9/novel/2/"},
            {"id":1,"mainText":"第1話"}]}}"#,
        );
        let work = parse::<Detail>(&html)
            .expect("a page")
            .expect("data")
            .default
            .expect("a series");
        let read: Vec<_> = chapters(9, work.chapters)
            .into_iter()
            .map(|chapter| (chapter.title, chapter.url, chapter.locked))
            .collect();
        let chapter = |title: &str, id: u32, locked| {
            (
                title.to_owned(),
                format!("https://www.ganganonline.com/title/9/chapter/{id}"),
                locked,
            )
        };
        assert_eq!(
            read,
            [
                chapter("第1話", 1, false),
                chapter("第2話", 3, true),
                chapter("第3話-1 Part", 4, false),
                chapter("第3話-2", 5, true),
            ]
        );
    }

    #[test]
    fn a_chapters_page_has_pages_only_when_its_free() {
        let read = |html: &str| parse::<Viewer>(html).expect("a page");
        let series = read(&page(r#"{"default":{"titleName":"Name"}}"#));
        assert!(series.expect("data").pages.is_none());
        let empty = r#"<script id="__NEXT_DATA__">{"props":{"pageProps":{}}}</script>"#;
        assert!(read(empty).is_none());
        let viewer = read(&page(
            r#"{"pages":[{"image":{"imageUrl":"/a.webp?hash=1"}},{"linkImage":{"imageUrl":"/ad.webp"}}],
            "chapterName":"第1話","ifLeftStart":true}"#,
        ))
        .expect("data");
        assert_eq!(
            viewer
                .pages
                .expect("pages")
                .into_iter()
                .filter_map(|page| page.image)
                .count(),
            1
        );
        assert!(viewer.if_left_start);
    }

    #[test]
    fn matches_every_word_in_the_name_or_the_author() {
        let title = TitleLink {
            title_id: 1,
            name: "Example 物語".to_owned(),
            author: "Author".to_owned(),
            image_url: None,
        };
        assert!(matches(&title, "example"));
        assert!(matches(&title, "物語 author"));
        assert!(!matches(&title, "example other"));
    }
}
