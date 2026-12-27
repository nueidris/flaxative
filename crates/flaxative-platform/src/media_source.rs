//! The bytes of a playing video, over HTTP ranges (Text chat spec §19.2, plan Task 68).
//!
//! [`HttpRangeSource`] reads a media file at any offset the way a browser's `<video>` does:
//! with `Range: bytes=a-b` requests for [`BLOCK_SIZE`] blocks, reading [`READ_AHEAD_BLOCKS`]
//! blocks ahead in the background and keeping the last [`CACHE_BLOCKS`] blocks used (about
//! 8 MiB per source). The media proxy answers ranges for stored and external media
//! (`fluxer_media_proxy/src/server/stored/mod.rs`, `server/external/mod.rs`); a server that
//! answers `200` instead of `206` has its body read whole, once, up to
//! [`MAX_UNRANGED_BYTES`].
//!
//! Reads block: the player calls them from its demux thread. The requests run as tasks on the
//! tokio runtime given at open while the calling thread waits for them, so the caller must not
//! be one of that runtime's workers (the blocking pool and plain threads are fine).
//!
//! Only the instance's media hosts are fetched from ([`MediaHttp::set_media_hosts`]), with
//! the HTTP client the image cache shares ([`MediaHttp`]). The URL of an attachment is
//! signed: it never reaches a log, an error's text or a `Debug` output.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, RANGE};
use tokio::runtime::Handle;
use url::{Origin, Url};

/// One range request: 256 KiB.
pub const BLOCK_SIZE: u64 = 256 * 1024;
/// Blocks fetched ahead of the one being read.
pub const READ_AHEAD_BLOCKS: u64 = 2;
/// Blocks kept per source, least recently used dropped first: 8 MiB.
pub const CACHE_BLOCKS: usize = 32;
/// Most a server that does not answer ranges may send: its body is held whole.
pub const MAX_UNRANGED_BYTES: u64 = 100 * 1024 * 1024;

/// The `User-Agent` of the media and image requests.
pub const USER_AGENT: &str = concat!("Flaxative/", env!("CARGO_PKG_VERSION"));

/// How long a connection may take to open.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a response may stay silent.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Why a media source could not be opened or read. The text holds no URL.
#[derive(Debug, thiserror::Error)]
pub enum MediaSourceError {
    /// Not `http` or `https`.
    #[error("unsupported URL scheme")]
    UnsupportedScheme,
    /// Not one of the instance's media hosts.
    #[error("the media is not on the instance's media host")]
    ForeignHost,
    /// The server answered with an error status. 403 and 404 are what an expired signed
    /// attachment URL gets ([`Self::is_expired_url`]).
    #[error("the server answered HTTP {0}")]
    Status(u16),
    /// Larger than [`MAX_UNRANGED_BYTES`] from a server that does not answer ranges.
    #[error(
        "the media is larger than {MAX_UNRANGED_BYTES} bytes and the server does not answer ranges"
    )]
    TooLarge,
    /// The answer is not what a range request expects.
    #[error("the server's answer is malformed: {0}")]
    Malformed(&'static str),
    /// The request failed (connection, timeout, body, the runtime gone); the text holds no
    /// URL.
    #[error("the request failed: {0}")]
    Network(String),
}

impl MediaSourceError {
    /// Whether this is what an expired signed attachment URL gets (403 or 404; the media
    /// proxy answers 404 for a bad or expired signature, `server/attachment_signature.rs`),
    /// so that refreshing the URL may help.
    #[must_use]
    pub fn is_expired_url(&self) -> bool {
        matches!(self, Self::Status(403 | 404))
    }

    fn network(error: &reqwest::Error) -> Self {
        // Only the kind: reqwest's own text names the URL.
        let kind = if error.is_timeout() {
            "timed out"
        } else if error.is_connect() {
            "cannot connect"
        } else if error.is_body() || error.is_decode() {
            "the body broke off"
        } else {
            "request error"
        };
        Self::Network(kind.to_owned())
    }

    fn into_io(self) -> io::Error {
        let kind = match &self {
            Self::Network(_) => io::ErrorKind::ConnectionAborted,
            Self::Status(_) => io::ErrorKind::NotFound,
            _ => io::ErrorKind::InvalidData,
        };
        io::Error::new(kind, self.to_string())
    }
}

/// The HTTP client of media playback and of the image cache (one connection pool, one user
/// agent, the same timeouts), and the hosts media may come from. Cheap to clone; clones
/// share both.
#[derive(Clone)]
pub struct MediaHttp {
    client: reqwest::Client,
    /// The same settings, following a redirect only to one of the media hosts: the client of
    /// restricted loads (member banners and fonts, [`restricted_client`](Self::restricted_client)).
    restricted: reqwest::Client,
    hosts: Arc<RwLock<Vec<Origin>>>,
    max_unranged_bytes: u64,
}

impl Default for MediaHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for MediaHttp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaHttp")
            .field("hosts", &self.read_hosts().len())
            .finish_non_exhaustive()
    }
}

impl MediaHttp {
    /// A client with no media host yet: every URL is refused until
    /// [`set_media_hosts`](Self::set_media_hosts).
    #[must_use]
    pub fn new() -> Self {
        let builder = || {
            reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .connect_timeout(CONNECT_TIMEOUT)
                .read_timeout(READ_TIMEOUT)
        };
        // Building only fails if the TLS backend cannot start; the default client then
        // reports that on the first request instead of here.
        let client = builder().build().unwrap_or_default();
        let hosts: Arc<RwLock<Vec<Origin>>> = Arc::default();
        let allowed = Arc::clone(&hosts);
        let restricted = builder()
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                let hosts = allowed.read().unwrap_or_else(PoisonError::into_inner);
                // The origin the load was asked of: one account's media host (hostile-server
                // review, nit 6). A redirect keeps its scheme, host and port, so it neither goes
                // to another account's media host nor from `https` to `http`.
                let same_origin = attempt
                    .previous()
                    .first()
                    .is_some_and(|first| first.origin() == attempt.url().origin());
                if attempt.previous().len() >= MAX_RESTRICTED_REDIRECTS {
                    attempt.error("too many redirects")
                } else if !same_origin {
                    attempt.error("redirect off the load's own origin")
                } else if host_allowed(&hosts, attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.error("redirect off the media hosts")
                }
            }))
            .build()
            .unwrap_or_else(|_| {
                reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .unwrap_or_default()
            });
        Self {
            client,
            restricted,
            hosts,
            max_unranged_bytes: MAX_UNRANGED_BYTES,
        }
    }

    /// The same client, refusing unranged bodies above `max` instead of
    /// [`MAX_UNRANGED_BYTES`]. For tests.
    #[must_use]
    pub fn with_max_unranged_bytes(mut self, max: u64) -> Self {
        self.max_unranged_bytes = max;
        self
    }

    /// The shared client.
    #[must_use]
    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// The origins (scheme, host and port; multi-instance spec §11, #1369) media may be fetched
    /// from: the instance's media and static endpoints. Replaces the previous ones.
    pub fn set_media_hosts<'a>(&self, endpoints: impl IntoIterator<Item = &'a Url>) {
        let hosts = endpoints
            .into_iter()
            .map(Url::origin)
            .filter(Origin::is_tuple)
            .collect();
        *self.hosts.write().unwrap_or_else(PoisonError::into_inner) = hosts;
    }

    /// The client of restricted loads: as [`client`](Self::client), but a redirect is
    /// followed only within the origin (scheme, host, port) the load was asked of, and only to
    /// one of the media hosts (anything else is an error before any request to it), at most
    /// [`MAX_RESTRICTED_REDIRECTS`] times.
    #[must_use]
    pub fn restricted_client(&self) -> &reqwest::Client {
        &self.restricted
    }

    /// Whether `url` is on one of the media hosts: the same origin (scheme, host and port) as
    /// one of them.
    #[must_use]
    pub fn allows(&self, url: &Url) -> bool {
        host_allowed(&self.read_hosts(), url)
    }

    fn read_hosts(&self) -> std::sync::RwLockReadGuard<'_, Vec<Origin>> {
        self.hosts.read().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Most redirects a restricted load follows (each to a media host).
pub const MAX_RESTRICTED_REDIRECTS: usize = 5;

/// Whether `url`'s origin (scheme, host and port) is among `hosts`.
fn host_allowed(hosts: &[Origin], url: &Url) -> bool {
    let origin = url.origin();
    origin.is_tuple() && hosts.contains(&origin)
}

/// A media file read over HTTP ranges. Cheap to share (`Arc`); see the module documentation.
pub struct HttpRangeSource {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for HttpRangeSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the URL: it is signed.
        f.debug_struct("HttpRangeSource")
            .field("len", &self.inner.len)
            .field("ranged", &matches!(self.inner.body, Body::Ranged))
            .finish_non_exhaustive()
    }
}

struct Inner {
    client: reqwest::Client,
    url: Url,
    handle: Handle,
    len: Option<u64>,
    body: Body,
    blocks: Mutex<Blocks>,
    /// Signalled whenever a fetch ends.
    fetched: Condvar,
}

enum Body {
    /// Read in blocks.
    Ranged,
    /// The server sent it whole.
    Whole(Arc<[u8]>),
}

#[derive(Default)]
struct Blocks {
    cached: HashMap<u64, Cached>,
    in_flight: HashSet<u64>,
    clock: u64,
}

struct Cached {
    bytes: Arc<[u8]>,
    last_used: u64,
}

impl Blocks {
    fn get(&mut self, index: u64) -> Option<Arc<[u8]>> {
        self.clock += 1;
        let clock = self.clock;
        self.cached.get_mut(&index).map(|cached| {
            cached.last_used = clock;
            Arc::clone(&cached.bytes)
        })
    }

    fn insert(&mut self, index: u64, bytes: Arc<[u8]>) {
        while self.cached.len() >= CACHE_BLOCKS && !self.cached.contains_key(&index) {
            let Some(oldest) = self
                .cached
                .iter()
                .min_by_key(|(_, cached)| cached.last_used)
                .map(|(index, _)| *index)
            else {
                break;
            };
            self.cached.remove(&oldest);
        }
        self.clock += 1;
        self.cached.insert(
            index,
            Cached {
                bytes,
                last_used: self.clock,
            },
        );
    }
}

impl HttpRangeSource {
    /// Opens `url`: one request for the first block, which tells the length (from
    /// `Content-Range`) and whether the server answers ranges. Waits for the request, which
    /// runs on `handle`; call it from a thread that is not one of its workers (the blocking
    /// pool, the player's thread).
    ///
    /// # Errors
    ///
    /// See [`MediaSourceError`]; a foreign host is refused before any request.
    pub fn open(client: &MediaHttp, url: Url, handle: Handle) -> Result<Self, MediaSourceError> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(MediaSourceError::UnsupportedScheme);
        }
        if !client.allows(&url) {
            return Err(MediaSourceError::ForeignHost);
        }
        let http = client.client.clone();
        let max_unranged = client.max_unranged_bytes;
        let first = wait(
            &handle,
            open_request(http.clone(), url.clone(), max_unranged),
        )??;
        let (len, body, block0) = match first {
            First::Ranged { len, block } => (len, Body::Ranged, Some(block)),
            First::Whole(bytes) => (Some(bytes.len() as u64), Body::Whole(bytes), None),
        };
        tracing::debug!(len, ranged = block0.is_some(), "media source opened");
        let mut blocks = Blocks::default();
        if let Some(block) = block0 {
            blocks.insert(0, block);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                client: http,
                url,
                handle,
                len,
                body,
                blocks: Mutex::new(blocks),
                fetched: Condvar::new(),
            }),
        })
    }

    /// The length of the file, when the server said it.
    #[must_use]
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> Option<u64> {
        self.inner.len
    }

    /// Reads up to `buf.len()` bytes at `offset` (at most to the end of one block); `Ok(0)` is
    /// the end of the file. Blocks while the block is fetched.
    ///
    /// # Errors
    ///
    /// The request failed; the error's text holds no URL.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if let Body::Whole(bytes) = &self.inner.body {
            let Some(rest) = usize::try_from(offset)
                .ok()
                .and_then(|start| bytes.get(start..))
            else {
                return Ok(0);
            };
            let n = rest.len().min(buf.len());
            buf[..n].copy_from_slice(&rest[..n]);
            return Ok(n);
        }
        if self.inner.len.is_some_and(|len| offset >= len) {
            return Ok(0);
        }
        let index = offset / BLOCK_SIZE;
        for ahead in 1..=READ_AHEAD_BLOCKS {
            Inner::prefetch(&self.inner, index.saturating_add(ahead));
        }
        let block = self.inner.block(index)?;
        let start = usize::try_from(offset - index * BLOCK_SIZE).unwrap_or(usize::MAX);
        let Some(rest) = block.get(start..) else {
            return Ok(0);
        };
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }
}

impl Inner {
    fn blocks(&self) -> MutexGuard<'_, Blocks> {
        // Every critical section leaves the map consistent, also one that panicked.
        self.blocks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn past_end(&self, index: u64) -> bool {
        self.len
            .is_some_and(|len| index.saturating_mul(BLOCK_SIZE) >= len)
    }

    /// Block `index`, from the cache, from a fetch in flight, or fetched now.
    fn block(&self, index: u64) -> io::Result<Arc<[u8]>> {
        let mut blocks = self.blocks();
        loop {
            if let Some(bytes) = blocks.get(index) {
                return Ok(bytes);
            }
            if !blocks.in_flight.contains(&index) {
                break;
            }
            blocks = self
                .fetched
                .wait(blocks)
                .unwrap_or_else(PoisonError::into_inner);
        }
        blocks.in_flight.insert(index);
        drop(blocks);
        let result = wait(
            &self.handle,
            fetch_block(self.client.clone(), self.url.clone(), index, self.len),
        )
        .and_then(|result| result);
        let mut blocks = self.blocks();
        blocks.in_flight.remove(&index);
        let result = match result {
            Ok(bytes) => {
                blocks.insert(index, Arc::clone(&bytes));
                Ok(bytes)
            }
            Err(error) => {
                tracing::debug!(%error, index, "a media block could not be fetched");
                Err(error.into_io())
            }
        };
        drop(blocks);
        self.fetched.notify_all();
        result
    }

    /// Starts fetching block `index` in the background unless it is cached, in flight or past
    /// the end.
    fn prefetch(this: &Arc<Self>, index: u64) {
        if this.past_end(index) {
            return;
        }
        {
            let mut blocks = this.blocks();
            if blocks.cached.contains_key(&index) || !blocks.in_flight.insert(index) {
                return;
            }
        }
        let fetch = ReadAhead {
            inner: Arc::clone(this),
            index,
        };
        this.handle.spawn(async move {
            let inner = &fetch.inner;
            match fetch_block(inner.client.clone(), inner.url.clone(), index, inner.len).await {
                Ok(bytes) => inner.blocks().insert(index, bytes),
                // The reader fetches it again when it gets there, and reports the error then.
                Err(error) => tracing::debug!(%error, index, "a media read-ahead failed"),
            }
        });
    }
}

/// A block marked in flight by [`Inner::prefetch`]. The mark goes with this, also when the
/// runtime ends and drops the task: a reader waiting for the block would never wake otherwise.
struct ReadAhead {
    inner: Arc<Inner>,
    index: u64,
}

impl Drop for ReadAhead {
    fn drop(&mut self) {
        self.inner.blocks().in_flight.remove(&self.index);
        self.inner.fetched.notify_all();
    }
}

/// What the first request found.
enum First {
    Ranged { len: Option<u64>, block: Arc<[u8]> },
    Whole(Arc<[u8]>),
}

/// Runs `future` on `handle` and waits for it on this thread.
fn wait<T: Send + 'static>(
    handle: &Handle,
    future: impl Future<Output = T> + Send + 'static,
) -> Result<T, MediaSourceError> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    handle.spawn(async move {
        let _ = tx.send(future.await);
    });
    rx.recv()
        .map_err(|_| MediaSourceError::Network("the runtime is gone".to_owned()))
}

async fn open_request(
    client: reqwest::Client,
    url: Url,
    max_unranged: u64,
) -> Result<First, MediaSourceError> {
    let response = client
        .get(url)
        .header(RANGE, format!("bytes=0-{}", BLOCK_SIZE - 1))
        .send()
        .await
        .map_err(|error| MediaSourceError::network(&error))?;
    match response.status() {
        StatusCode::PARTIAL_CONTENT => {
            let range = content_range(&response).ok_or(MediaSourceError::Malformed(
                "a 206 without a valid Content-Range",
            ))?;
            if range.start != 0 {
                return Err(MediaSourceError::Malformed(
                    "a range that does not start at 0",
                ));
            }
            let block = body(response, BLOCK_SIZE).await?;
            Ok(First::Ranged {
                len: range.size,
                block,
            })
        }
        StatusCode::OK => {
            if response
                .content_length()
                .is_some_and(|length| length > max_unranged)
            {
                return Err(MediaSourceError::TooLarge);
            }
            Ok(First::Whole(body(response, max_unranged).await?))
        }
        // An empty file (`bytes */0`).
        StatusCode::RANGE_NOT_SATISFIABLE => Ok(First::Whole(Arc::from(Vec::new()))),
        status => Err(MediaSourceError::Status(status.as_u16())),
    }
}

async fn fetch_block(
    client: reqwest::Client,
    url: Url,
    index: u64,
    len: Option<u64>,
) -> Result<Arc<[u8]>, MediaSourceError> {
    let start = index.saturating_mul(BLOCK_SIZE);
    let mut end = start.saturating_add(BLOCK_SIZE - 1);
    if let Some(len) = len {
        end = end.min(len.saturating_sub(1));
    }
    let response = client
        .get(url)
        .header(RANGE, format!("bytes={start}-{end}"))
        .send()
        .await
        .map_err(|error| MediaSourceError::network(&error))?;
    match response.status() {
        StatusCode::PARTIAL_CONTENT => {
            let range = content_range(&response).ok_or(MediaSourceError::Malformed(
                "a 206 without a valid Content-Range",
            ))?;
            if range.start != start {
                return Err(MediaSourceError::Malformed(
                    "a range other than the one asked",
                ));
            }
            body(response, BLOCK_SIZE).await
        }
        // Past the end of a file of unknown length.
        StatusCode::RANGE_NOT_SATISFIABLE => Ok(Arc::from(Vec::new())),
        StatusCode::OK => Err(MediaSourceError::Malformed(
            "the server stopped answering ranges",
        )),
        status => Err(MediaSourceError::Status(status.as_u16())),
    }
}

/// `Content-Range: bytes a-b/size` (`size` may be `*`), as the media proxy writes it
/// (`fluxer_media_proxy/src/http_headers.rs`, parsed like `src/range.rs`).
#[derive(Debug, PartialEq, Eq)]
struct ContentRange {
    start: u64,
    size: Option<u64>,
}

fn content_range(response: &reqwest::Response) -> Option<ContentRange> {
    parse_content_range(response.headers().get(CONTENT_RANGE)?.to_str().ok()?)
}

fn parse_content_range(raw: &str) -> Option<ContentRange> {
    let (unit, spec) = raw.trim().split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (range, size) = spec.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let start: u64 = start.trim().parse().ok()?;
    let end: u64 = end.trim().parse().ok()?;
    if end < start {
        return None;
    }
    let size = match size.trim() {
        "*" => None,
        size => {
            let size: u64 = size.parse().ok()?;
            if end >= size {
                return None;
            }
            Some(size)
        }
    };
    Some(ContentRange { start, size })
}

/// The body, refused past `max` bytes.
async fn body(mut response: reqwest::Response, max: u64) -> Result<Arc<[u8]>, MediaSourceError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| MediaSourceError::network(&error))?
    {
        if (bytes.len() + chunk.len()) as u64 > max {
            return Err(MediaSourceError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Arc::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range_parses_like_the_media_proxy() {
        assert_eq!(
            parse_content_range("bytes 0-262143/600000"),
            Some(ContentRange {
                start: 0,
                size: Some(600_000)
            })
        );
        assert_eq!(
            parse_content_range("bytes 10-20/*"),
            Some(ContentRange {
                start: 10,
                size: None
            })
        );
        for bad in [
            "bytes 20-10/100",
            "bytes 0-100/100",
            "items 0-1/2",
            "bytes */100",
            "bytes 0-1",
            "",
        ] {
            assert_eq!(parse_content_range(bad), None, "{bad}");
        }
    }

    /// #1369: media hosts are compared by origin, scheme included; the port defaults by scheme.
    #[test]
    fn media_hosts_are_compared_by_origin() {
        let http = MediaHttp::new();
        let url = |text: &str| Url::parse(text).expect("url");
        http.set_media_hosts([&url("https://Media.Example:443/"), &url("data:,x")]);
        assert!(http.allows(&url("https://media.example/x")));
        assert!(http.allows(&url("https://MEDIA.example:443/attachments/1/a.png")));
        for refused in [
            "http://media.example:443/x",
            "http://media.example/x",
            "https://media.example:8443/x",
            "https://other.example/x",
            "wss://media.example:443/x",
            "data:,x",
        ] {
            assert!(!http.allows(&url(refused)), "{refused}");
        }
        http.set_media_hosts([&url("http://127.0.0.1:8080/media/")]);
        assert!(http.allows(&url("http://127.0.0.1:8080/x")));
        assert!(!http.allows(&url("https://127.0.0.1:8080/x")));
        assert!(!http.allows(&url("https://media.example/x")), "replaced");
    }

    #[test]
    fn the_least_recently_used_block_goes_first() {
        let mut blocks = Blocks::default();
        for index in 0..CACHE_BLOCKS as u64 {
            blocks.insert(index, Arc::from(vec![0u8; 1]));
        }
        // Block 0 is used again, so block 1 is the oldest.
        assert!(blocks.get(0).is_some());
        blocks.insert(100, Arc::from(vec![0u8; 1]));
        assert_eq!(blocks.cached.len(), CACHE_BLOCKS);
        assert!(blocks.get(0).is_some());
        assert!(blocks.get(1).is_none());
    }
}
