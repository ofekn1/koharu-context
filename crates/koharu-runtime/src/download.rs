//! File downloads and progress events.

use std::{
    path::Path,
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use backon::{ExponentialBuilder, Retryable};
use futures::{StreamExt, TryStreamExt, stream};
use parking_lot::Mutex;
use reqwest::{StatusCode, header};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncSeekExt, AsyncWriteExt, BufWriter},
    sync::broadcast,
};

use crate::{Awake, keep_awake, network};

const EVENT_CAPACITY: usize = 256;
const CHUNK_SIZE: u64 = 64 * 1024 * 1024;
/// Connections for one file. A model's files come together, and every range asks Hugging Face where
/// the file is, so more could have it refuse the next ones for a while.
const CONNECTIONS: usize = 8;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);
const RETRY_MAX_DELAY: Duration = Duration::from_secs(5);
const RETRY_MIN_DELAY: Duration = Duration::from_millis(250);
const WRITE_BUFFER_SIZE: usize = 256 * 1024;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static EVENTS: LazyLock<broadcast::Sender<Event>> =
    LazyLock::new(|| broadcast::channel(EVENT_CAPACITY).0);
type DownloadClient = Arc<reqwest_middleware::ClientWithMiddleware>;

static CLIENT: OnceLock<DownloadClient> = OnceLock::new();

struct Activity {
    id: u64,
    name: String,
    counted: Mutex<Counted>,
    /// Whether it told how it ended.
    ended: bool,
    _awake: Awake,
}

/// The bytes a download has so far, and when it last told of them.
struct Counted {
    completed: u64,
    total: u64,
    reported: Instant,
}

#[derive(Clone, Copy)]
struct Chunk {
    start: u64,
    end: u64,
}

impl Chunk {
    const fn len(self) -> u64 {
        self.end - self.start + 1
    }
}

impl Activity {
    fn start(name: String) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let _ = EVENTS.send(Event::Started {
            id,
            name: name.clone(),
        });
        Self {
            id,
            name,
            counted: Mutex::new(Counted {
                completed: 0,
                total: 0,
                reported: Instant::now(),
            }),
            ended: false,
            _awake: keep_awake(),
        }
    }

    /// Starts counting from nothing towards `total`, which is 0 while it isn't known. A download
    /// that starts over begins again.
    fn begin(&self, total: u64) {
        let mut counted = self.counted.lock();
        counted.completed = 0;
        counted.total = total;
        self.report(&mut counted);
    }

    /// Counts `bytes` more, and tells of them at most once per `PROGRESS_INTERVAL`.
    fn arrived(&self, bytes: u64) {
        let mut counted = self.counted.lock();
        counted.completed += bytes;
        if counted.reported.elapsed() >= PROGRESS_INTERVAL {
            self.report(&mut counted);
        }
    }

    /// Takes back the `bytes` of a range that starts over, so they aren't counted twice.
    fn lost(&self, bytes: u64) {
        let mut counted = self.counted.lock();
        counted.completed -= bytes;
        self.report(&mut counted);
    }

    /// Tells of the last bytes, which `arrived` can have kept to itself.
    fn arrived_whole(&self) {
        self.report(&mut self.counted.lock());
    }

    fn report(&self, counted: &mut Counted) {
        counted.reported = Instant::now();
        let _ = EVENTS.send(Event::Progress {
            id: self.id,
            name: self.name.clone(),
            completed: counted.completed,
            total: counted.total,
        });
    }

    async fn finish(mut self, destination: &Path, result: Result<()>) -> Result<()> {
        match result {
            Ok(()) => {
                self.ended = true;
                let _ = EVENTS.send(Event::Finished { id: self.id });
                Ok(())
            }
            Err(error) => {
                let _ = tokio::fs::remove_file(destination).await;
                // Only now: a download dropped while it waits above still has to end.
                self.ended = true;
                let _ = EVENTS.send(Event::Failed {
                    id: self.id,
                    name: self.name.clone(),
                    error: error.to_string(),
                });
                Err(error)
            }
        }
    }
}

impl Drop for Activity {
    /// A model's files are fetched together, and when one fails the others are dropped under way.
    fn drop(&mut self) {
        if !self.ended {
            let _ = EVENTS.send(Event::Dropped { id: self.id });
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Event {
    Started {
        id: u64,
        name: String,
    },
    Progress {
        id: u64,
        name: String,
        completed: u64,
        total: u64,
    },
    Finished {
        id: u64,
    },
    Failed {
        id: u64,
        name: String,
        error: String,
    },
    /// Given up before it ended, without a failure of its own.
    Dropped {
        id: u64,
    },
}

#[must_use]
pub fn subscribe() -> broadcast::Receiver<Event> {
    EVENTS.subscribe()
}

fn client(http: reqwest::Client, max_retries: usize) -> DownloadClient {
    CLIENT
        .get_or_init(|| {
            Arc::new(
                reqwest_middleware::ClientBuilder::new(http)
                    .with(reqwest_retry::RetryTransientMiddleware::new_with_policy(
                        reqwest_retry::policies::ExponentialBackoff::builder()
                            .build_with_max_retries(max_retries as u32),
                    ))
                    .build(),
            )
        })
        .clone()
}

/// Downloads `url` to `destination`, named after the last part of its path.
pub(crate) async fn fetch(url: &str, destination: &Path) -> Result<()> {
    let name = reqwest::Url::parse(url)
        .ok()
        .and_then(|url| {
            url.path_segments()
                .and_then(|mut segments| segments.next_back())
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "download".to_owned());
    fetch_as(&name, url, destination).await
}

/// Downloads `url` to `destination`, shown to the user as `name`.
pub(crate) async fn fetch_as(name: &str, url: &str, destination: &Path) -> Result<()> {
    let config = network::config()?;
    let http = network::http()?;
    let read_timeout = Duration::from_secs(config.read_timeout.max(1));
    let max_retries = config.max_retries as usize;
    let client = client(http, max_retries);
    let activity = Activity::start(name.to_owned());
    let result = fetch_http(
        &activity,
        &client,
        url,
        destination,
        read_timeout,
        max_retries,
    )
    .await;
    activity.finish(destination, result).await
}

async fn fetch_http(
    activity: &Activity,
    client: &reqwest_middleware::ClientWithMiddleware,
    url: &str,
    destination: &Path,
    read_timeout: Duration,
    max_retries: usize,
) -> Result<()> {
    let response = tokio::time::timeout(
        read_timeout,
        client
            .get(url)
            .header(header::RANGE, "bytes=0-0")
            .header(header::ACCEPT_ENCODING, "identity")
            .send(),
    )
    .await
    .context("download probe timed out")??;
    if response.status() == StatusCode::PARTIAL_CONTENT {
        let content_range = response
            .headers()
            .get(header::CONTENT_RANGE)
            .context("range probe omitted Content-Range")?
            .to_str()?;
        let (_, total) = content_range
            .split_once('/')
            .context("range probe returned invalid Content-Range")?;
        let total = total.parse::<u64>()?;
        if total == 0 {
            tokio::fs::File::create(destination).await?;
            return Ok(());
        }
        return fetch_ranges(
            activity,
            client,
            url,
            destination,
            total,
            read_timeout,
            max_retries,
        )
        .await;
    }
    if response.status() == StatusCode::RANGE_NOT_SATISFIABLE
        && response
            .headers()
            .get(header::CONTENT_RANGE)
            .is_some_and(|value| value == "bytes */0")
    {
        tokio::fs::File::create(destination).await?;
        return Ok(());
    }
    let response = response.error_for_status()?;
    drop(response);
    (|| fetch_stream(activity, client, url, destination, read_timeout))
        .retry(backoff(max_retries))
        .when(retryable)
        .notify(|error, delay| tracing::warn!(?delay, %error, "retrying download stream"))
        .await
}

async fn fetch_stream(
    activity: &Activity,
    client: &reqwest_middleware::ClientWithMiddleware,
    url: &str,
    destination: &Path,
    read_timeout: Duration,
) -> Result<()> {
    let response = tokio::time::timeout(
        read_timeout,
        client
            .get(url)
            .header(header::ACCEPT_ENCODING, "identity")
            .send(),
    )
    .await
    .context("download request timed out")??
    .error_for_status()?;
    let total = response.content_length().unwrap_or(0);
    let mut body = response.bytes_stream();
    let mut output = BufWriter::with_capacity(
        WRITE_BUFFER_SIZE,
        tokio::fs::File::create(destination).await?,
    );
    activity.begin(total);
    let mut completed = 0;
    while let Some(bytes) = tokio::time::timeout(read_timeout, body.next())
        .await
        .context("download read timed out")?
    {
        let bytes = bytes?;
        output.write_all(&bytes).await?;
        completed += bytes.len() as u64;
        activity.arrived(bytes.len() as u64);
    }
    output.flush().await?;
    activity.arrived_whole();
    if total > 0 {
        ensure!(
            completed == total,
            "download ended after {completed} of {total} bytes"
        );
    }
    Ok(())
}

async fn fetch_ranges(
    activity: &Activity,
    client: &reqwest_middleware::ClientWithMiddleware,
    url: &str,
    destination: &Path,
    total: u64,
    read_timeout: Duration,
    max_retries: usize,
) -> Result<()> {
    tokio::fs::File::create(destination)
        .await?
        .set_len(total)
        .await?;
    activity.begin(total);
    let chunks = (0..total).step_by(CHUNK_SIZE as usize).map(|start| Chunk {
        start,
        end: (start + CHUNK_SIZE).min(total) - 1,
    });
    stream::iter(chunks)
        .map(|chunk| {
            (move || async move {
                let mut received = 0;
                let result = fetch_range(
                    activity,
                    client,
                    url,
                    destination,
                    total,
                    chunk,
                    read_timeout,
                    &mut received,
                )
                .await;
                if result.is_err() {
                    activity.lost(received);
                }
                result
            })
            .retry(backoff(max_retries))
            .when(retryable)
            .notify(move |error, delay| {
                tracing::warn!(start = chunk.start, end = chunk.end, ?delay, %error, "retrying download range");
            })
        })
        .buffer_unordered(CONNECTIONS)
        .try_collect::<()>()
        .await?;
    activity.arrived_whole();
    Ok(())
}

/// Fetches `chunk` into its place in `destination`, counting its bytes in `received` as they
/// arrive, so they can be taken back when it fails.
#[allow(clippy::too_many_arguments)]
async fn fetch_range(
    activity: &Activity,
    client: &reqwest_middleware::ClientWithMiddleware,
    url: &str,
    destination: &Path,
    total: u64,
    chunk: Chunk,
    read_timeout: Duration,
    received: &mut u64,
) -> Result<()> {
    let response = tokio::time::timeout(
        read_timeout,
        client
            .get(url)
            .header(
                header::RANGE,
                format!("bytes={}-{}", chunk.start, chunk.end),
            )
            .header(header::ACCEPT_ENCODING, "identity")
            .send(),
    )
    .await
    .context("download range request timed out")??
    .error_for_status()?;
    let expected = format!("bytes {}-{}/{}", chunk.start, chunk.end, total);
    let actual = response
        .headers()
        .get(header::CONTENT_RANGE)
        .context("download range omitted Content-Range")?
        .to_str()?;
    if actual != expected {
        bail!("download range returned {actual}, expected {expected}");
    }

    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .open(destination)
        .await?;
    file.seek(std::io::SeekFrom::Start(chunk.start)).await?;
    let mut file = BufWriter::with_capacity(WRITE_BUFFER_SIZE, file);
    let mut body = response.bytes_stream();
    while let Some(bytes) = tokio::time::timeout(read_timeout, body.next())
        .await
        .context("download range read timed out")?
    {
        let bytes = bytes?;
        file.write_all(&bytes).await?;
        *received += bytes.len() as u64;
        activity.arrived(bytes.len() as u64);
    }
    file.flush().await?;
    ensure!(
        *received == chunk.len(),
        "download range ended after {received} bytes"
    );
    Ok(())
}

fn backoff(max_retries: usize) -> ExponentialBuilder {
    ExponentialBuilder::default()
        .with_min_delay(RETRY_MIN_DELAY)
        .with_max_delay(RETRY_MAX_DELAY)
        .with_max_times(max_retries)
        .with_jitter()
}

fn retryable(error: &anyhow::Error) -> bool {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<reqwest::Error>())
        .map(|error| error.is_body() || error.is_decode())
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use tokio::{io::AsyncReadExt, net::TcpListener};

    use super::*;

    const PIECE: usize = 64 * 1024;
    const PIECES: usize = 8;
    const TOTAL: usize = PIECE * PIECES;
    const GAP: Duration = Duration::from_millis(80);

    /// A server of one file of `TOTAL` bytes, sent a piece at a time with a gap after each. It
    /// takes ranges when `ranges` is set, and breaks off the first `broken` answers half way.
    async fn serve(ranges: bool, broken: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let left = Arc::new(AtomicUsize::new(broken));
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let left = Arc::clone(&left);
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        request.push(socket.read_u8().await.unwrap());
                    }
                    let request = String::from_utf8(request).unwrap().to_lowercase();
                    let probe = request.contains("range: bytes=0-0\r\n");
                    let length = if probe && ranges { 1 } else { TOTAL };
                    let head = if ranges {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-{}/{TOTAL}",
                            length - 1
                        )
                    } else {
                        "HTTP/1.1 200 OK".to_owned()
                    };
                    let head =
                        format!("{head}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
                    socket.write_all(head.as_bytes()).await.unwrap();
                    if probe {
                        if ranges {
                            socket.write_all(&[7]).await.unwrap();
                        }
                        return;
                    }
                    let breaks = left
                        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                            left.checked_sub(1)
                        })
                        .is_ok();
                    for _ in 0..if breaks { PIECES / 2 } else { PIECES } {
                        // The client is gone when its download was dropped.
                        if socket.write_all(&[7; PIECE]).await.is_err() {
                            return;
                        }
                        tokio::time::sleep(GAP).await;
                    }
                });
            }
        });
        url
    }

    /// Downloads `url`, and returns every count told of on the way.
    async fn counts(url: &str) -> Vec<(u64, u64)> {
        let folder = tempfile::tempdir().unwrap();
        let destination = folder.path().join("file");
        let client = reqwest_middleware::ClientBuilder::new(reqwest::Client::new()).build();
        let mut events = subscribe();
        let activity = Activity::start("file".to_owned());
        let id = activity.id;
        let result = fetch_http(
            &activity,
            &client,
            url,
            &destination,
            Duration::from_secs(5),
            3,
        )
        .await;
        activity.finish(&destination, result).await.unwrap();
        assert_eq!(tokio::fs::read(&destination).await.unwrap(), [7; TOTAL]);

        let mut counts = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let Event::Progress {
                id: of,
                completed,
                total,
                ..
            } = event
                && of == id
            {
                counts.push((completed, total));
            }
        }
        counts
    }

    #[tokio::test]
    async fn a_range_is_counted_as_its_bytes_arrive() {
        let counts = counts(&serve(true, 0).await).await;
        assert_eq!(counts.first(), Some(&(0, TOTAL as u64)));
        assert_eq!(counts.last(), Some(&(TOTAL as u64, TOTAL as u64)));
        assert!(counts.is_sorted(), "{counts:?}");
        // The file is one range, so counting whole ranges tells of nothing between.
        let between = counts
            .iter()
            .filter(|(completed, _)| (1..TOTAL as u64).contains(completed))
            .count();
        assert!(between >= PIECES / 2, "{counts:?}");
    }

    #[tokio::test]
    async fn a_range_tried_again_is_not_counted_twice() {
        let counts = counts(&serve(true, 1).await).await;
        let falls = counts
            .windows(2)
            .filter(|pair| pair[1].0 < pair[0].0)
            .collect::<Vec<_>>();
        assert_eq!(falls.len(), 1, "{counts:?}");
        assert_eq!(
            falls[0][1].0, 0,
            "the broken range's bytes stayed: {counts:?}"
        );
        assert!(counts.iter().all(|(completed, total)| completed <= total));
        assert_eq!(counts.last(), Some(&(TOTAL as u64, TOTAL as u64)));
    }

    #[tokio::test]
    async fn a_download_in_one_piece_shows_its_progress() {
        for broken in [0, 1] {
            let counts = counts(&serve(false, broken).await).await;
            assert!(counts.len() > PIECES / 2, "{counts:?}");
            assert!(counts.iter().all(|(completed, total)| completed <= total));
            assert_eq!(counts.last(), Some(&(TOTAL as u64, TOTAL as u64)));
        }
    }

    #[tokio::test]
    async fn a_dropped_download_ends() {
        let mut events = subscribe();
        let activity = Activity::start("dropped".to_owned());
        let id = activity.id;
        drop(activity);
        let mut dropped = false;
        while let Ok(event) = events.try_recv() {
            dropped |= event == Event::Dropped { id };
        }
        assert!(dropped);
    }

    #[tokio::test]
    async fn a_failed_download_dropped_as_it_ends_still_ends() {
        let folder = tempfile::tempdir().unwrap();
        let destination = folder.path().join("file");
        tokio::fs::write(&destination, [7]).await.unwrap();
        let mut events = subscribe();
        let activity = Activity::start("failed".to_owned());
        let ended = activity.id;
        {
            let finish = activity.finish(&destination, Err(anyhow::anyhow!("broken")));
            // It gets as far as removing the file, and is dropped there.
            let _ = futures::poll!(std::pin::pin!(finish));
        }
        let mut told = 0;
        while let Ok(event) = events.try_recv() {
            if let Event::Dropped { id } | Event::Failed { id, .. } = event {
                told += usize::from(id == ended);
            }
        }
        assert_eq!(told, 1);
    }
}
