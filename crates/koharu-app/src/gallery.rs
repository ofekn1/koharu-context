//! Fork: the gallery's switch and its requests to the sites the site readers read. The requests
//! carry the browser's cookies, so the user's sign-in to a site, in its sign-in window, applies to
//! them. The client and sign-out follow upstream's `crates/koharu-desktop/src/gallery/sites.rs` at
//! 1cc47386; the switch is the fork's, since the fork's Chromium reaches no outside host without
//! it.

use std::{sync::Arc, time::Duration};

use anyhow::{Context as _, Result, ensure};
use cef::{
    CookieVisitor, ImplBrowser as _, ImplBrowserHost as _, ImplCookieManager as _,
    ImplCookieVisitor, ImplRequestContext as _, WrapCookieVisitor, rc::Rc as _,
};
use koharu_extensions::Extension;
use parking_lot::Mutex;
use reqwest::{cookie::CookieStore, header::HeaderValue};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager as _};
use tauri_runtime_cef::CefRuntime;
use tokio::sync::oneshot;
use url::Url;

/// The window whose browser profile holds the cookies every window shares.
const MAIN: &str = "main";

/// The Gallery switch on Settings' Features page, off on a first run. Chromium reads it once at
/// startup, so turning it on reaches the sites from the next start.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) on: bool,
}

impl Settings {
    pub(crate) fn config() -> Result<koharu_config::Config<Self>> {
        koharu_config::load("gallery")
    }

    pub(crate) fn load() -> Result<Self> {
        Ok(*Self::config()?.read()?)
    }

    /// Refuses while the switch is off, so no site is asked anything.
    pub(crate) fn ensure_on() -> Result<()> {
        ensure!(Self::load()?.on, "the Gallery is off in Settings, Features");
        Ok(())
    }
}

/// The gallery as this run of Koharu has it.
pub(crate) struct Gallery {
    /// Whether Chromium can reach the sites, which its sign-in windows need: the switch as it was
    /// when Koharu started.
    pub(crate) online: bool,
    /// The client every site reader's request goes through.
    pub(crate) http: reqwest::Client,
}

impl Gallery {
    pub(crate) fn new(handle: AppHandle<CefRuntime>, online: bool) -> Result<Self> {
        let http = reqwest::Client::builder()
            .cookie_provider(Arc::new(Browser(handle)))
            // Fork: upstream sets no timeout. A site that stops answering then fails its request,
            // in place of leaving the Settings row or the series home waiting.
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self { online, http })
    }
}

/// Removes the site's session from the shared browser profile before account queries run again:
/// every cookie on its sign-in page's host or a parent domain of it, HttpOnly ones included, and
/// every cookie on a host its reader reads.
///
/// Fork: upstream clears only the cookies CEF gives for the sign-in page's address. That missed
/// the cookies of a reader on a host of its own, as comic.pixiv.net is beside pixiv's
/// accounts.pixiv.net, a session cookie among them, and partitioned cookies, which a lookup by
/// address skips. So this goes through every cookie and matches by domain.
pub(crate) async fn sign_out(
    handle: &AppHandle<CefRuntime>,
    reader: &'static dyn Extension,
) -> Result<()> {
    let page = Url::parse(
        reader
            .sign_in()
            .with_context(|| format!("{} has no sign-in", reader.name()))?,
    )?;
    let page = page
        .host_str()
        .context("the sign-in page has no host")?
        .to_owned();
    let webview = handle.get_webview_window(MAIN).context("no main webview")?;
    let (started, starting) = oneshot::channel();
    webview.with_webview(move |webview| {
        let result = (|| {
            let manager = webview
                .browser()
                .host()
                .and_then(|host| host.request_context())
                .and_then(|context| context.cookie_manager(None))
                .context("the browser has no cookie manager")?;
            let (finished, finishing) = oneshot::channel();
            let mut visitor =
                ForgetCookies::new(Arc::new(Mutex::new(Some(finished))), reader, page);
            ensure!(
                manager.visit_all_cookies(Some(&mut visitor)) != 0,
                "the browser couldn't clear the site's cookies"
            );
            Ok::<_, anyhow::Error>(finishing)
        })();
        let _ = started.send(result);
    })?;
    let finished = starting.await??;
    finished.await?;
    Ok(())
}

cef::wrap_cookie_visitor! {
    struct ForgetCookies {
        finished: Arc<Mutex<Option<oneshot::Sender<()>>>>,
        reader: &'static dyn Extension,
        // The sign-in page's host.
        page: String,
    }

    impl CookieVisitor {
        fn visit(
            &self,
            cookie: Option<&cef::Cookie>,
            _count: i32,
            _total: i32,
            delete_cookie: Option<&mut i32>,
        ) -> i32 {
            let forget = cookie.is_some_and(|cookie| {
                let domain = cookie.domain.to_string();
                let domain = domain.trim_start_matches('.');
                self.page == domain
                    || self.page.ends_with(&format!(".{domain}"))
                    || Url::parse(&format!("https://{domain}/"))
                        .is_ok_and(|host| self.reader.reads(&host))
            });
            if forget && let Some(delete_cookie) = delete_cookie {
                *delete_cookie = 1;
            }
            1
        }
    }
}

// CEF releases the visitor after traversal, including when there are no cookies.
impl Drop for ForgetCookies {
    fn drop(&mut self) {
        if let Some(finished) = self.finished.lock().take() {
            let _ = finished.send(());
        }
    }
}

/// The browser's cookies, which every window shares.
struct Browser(AppHandle<CefRuntime>);

impl CookieStore for Browser {
    /// A reply's cookies aren't kept: a site's session is the browser's.
    fn set_cookies(&self, _: &mut dyn Iterator<Item = &HeaderValue>, _: &Url) {}

    fn cookies(&self, url: &Url) -> Option<HeaderValue> {
        let cookies = self
            .0
            .get_webview_window(MAIN)?
            .cookies_for_url(url.clone())
            .inspect_err(|error| tracing::warn!("failed to read the browser's cookies: {error}"))
            .ok()?;
        let header = cookies
            .iter()
            .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
            .collect::<Vec<_>>()
            .join("; ");
        HeaderValue::from_str(&header)
            .ok()
            .filter(|header| !header.is_empty())
    }
}
