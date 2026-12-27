//! `HttpRangeSource` (Text chat 68): 256 KiB range requests with read-ahead and a block cache,
//! the capped whole-body fallback, the media host rule and URLs kept out of logs. Every server
//! is a local `wiremock`; the source is read from the test thread (never a runtime worker),
//! as the player's demux thread reads it.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use flaxative_platform::media_source::{
    BLOCK_SIZE, CACHE_BLOCKS, HttpRangeSource, MediaHttp, MediaSourceError,
};
use url::Url;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const BLOCK: usize = BLOCK_SIZE as usize;

/// `len` bytes, each its offset modulo 251, so any slice tells where it came from.
fn body(len: usize) -> Arc<Vec<u8>> {
    Arc::new((0..len).map(|i| (i % 251) as u8).collect())
}

/// Answers ranges like the media proxy (`fluxer_media_proxy/src/server/response/mod.rs`:
/// `206` with `Content-Range: bytes a-b/size`, `416` with `bytes */size`), or the whole body
/// with `200` when `ranges` is off; records every `Range` header it is sent.
#[derive(Clone)]
struct Media {
    body: Arc<Vec<u8>>,
    ranges: bool,
    status: Option<u16>,
    /// Every block but the first is answered only after a minute.
    stalled: bool,
    log: Arc<Mutex<Vec<Option<String>>>>,
}

impl Media {
    fn new(body: Arc<Vec<u8>>, ranges: bool) -> Self {
        Self {
            body,
            ranges,
            status: None,
            stalled: false,
            log: Arc::default(),
        }
    }

    fn requests(&self) -> Vec<Option<String>> {
        self.log.lock().unwrap().clone()
    }

    /// How many requests asked for block `index`.
    fn block_requests(&self, index: usize) -> usize {
        let wanted = format!("bytes={}-", index * BLOCK);
        self.requests()
            .iter()
            .filter(|range| range.as_deref().is_some_and(|r| r.starts_with(&wanted)))
            .count()
    }
}

impl Respond for Media {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let range = request
            .headers
            .get("range")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        self.log.lock().unwrap().push(range.clone());
        if let Some(status) = self.status {
            return ResponseTemplate::new(status);
        }
        let len = self.body.len();
        let parsed = range.as_deref().filter(|_| self.ranges).and_then(|range| {
            let (start, end) = range.strip_prefix("bytes=")?.split_once('-')?;
            Some((start.parse::<usize>().ok()?, end.parse::<usize>().ok()?))
        });
        match parsed {
            Some((start, _)) if start >= len => ResponseTemplate::new(416)
                .insert_header("content-range", format!("bytes */{len}").as_str()),
            Some((start, end)) => {
                let end = end.min(len - 1);
                let delay = if self.stalled && start > 0 {
                    Duration::from_secs(60)
                } else {
                    Duration::ZERO
                };
                ResponseTemplate::new(206)
                    .set_delay(delay)
                    .insert_header("accept-ranges", "bytes")
                    .insert_header(
                        "content-range",
                        format!("bytes {start}-{end}/{len}").as_str(),
                    )
                    .set_body_bytes(self.body[start..=end].to_vec())
            }
            None => ResponseTemplate::new(200).set_body_bytes(self.body.to_vec()),
        }
    }
}

struct Rig {
    runtime: tokio::runtime::Runtime,
    server: MockServer,
    http: MediaHttp,
}

impl Rig {
    fn new(media: &Media) -> Self {
        Self::with_http(media, MediaHttp::new())
    }

    fn with_http(media: &Media, http: MediaHttp) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let server = runtime.block_on(async {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .respond_with(media.clone())
                .mount(&server)
                .await;
            server
        });
        let origin = Url::parse(&server.uri()).unwrap();
        http.set_media_hosts([&origin]);
        Self {
            runtime,
            server,
            http,
        }
    }

    /// A signed attachment URL on the mock server.
    fn url(&self) -> Url {
        Url::parse(&format!(
            "{}/attachments/1/2/clip.mp4?ex=6935b1c0&is=69346040&hm=5ecre7",
            self.server.uri()
        ))
        .unwrap()
    }

    fn open(&self) -> Result<HttpRangeSource, MediaSourceError> {
        HttpRangeSource::open(&self.http, self.url(), self.runtime.handle().clone())
    }
}

fn read(source: &HttpRangeSource, offset: usize, len: usize) -> Vec<u8> {
    let mut buf = vec![0; len];
    let mut filled = 0;
    while filled < len {
        let n = source
            .read_at((offset + filled) as u64, &mut buf[filled..])
            .unwrap();
        if n == 0 {
            break;
        }
        filled += n;
    }
    buf.truncate(filled);
    buf
}

/// Waits for `condition`, which background read-ahead makes true. The deadline only bounds a
/// hang, so it is generous for a loaded or parallel CI runner.
fn eventually(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn range_source_reads_blocks_with_range_headers() {
    let data = body(BLOCK * 2 + 1000);
    let media = Media::new(Arc::clone(&data), true);
    let rig = Rig::new(&media);
    let source = rig.open().unwrap();

    assert_eq!(source.len(), Some(data.len() as u64));
    assert_eq!(
        media.requests().first().cloned().flatten().as_deref(),
        Some(format!("bytes=0-{}", BLOCK - 1).as_str()),
        "the first request asks for the first block"
    );
    // A read across the boundary of blocks 0 and 1.
    let offset = BLOCK - 100;
    assert_eq!(read(&source, offset, 300), data[offset..offset + 300]);
    assert!(
        media
            .requests()
            .contains(&Some(format!("bytes={}-{}", BLOCK, 2 * BLOCK - 1))),
        "block 1 was asked for as a range: {:?}",
        media.requests()
    );
    // The last, short block, and the end of the file.
    let tail = 2 * BLOCK + 900;
    assert_eq!(read(&source, tail, 500), data[tail..]);
    let mut buf = [0u8; 16];
    assert_eq!(source.read_at(data.len() as u64, &mut buf).unwrap(), 0);
    assert_eq!(source.read_at(u64::MAX, &mut buf).unwrap(), 0);
    assert!(
        media.requests().iter().all(Option::is_some),
        "every request is a range request"
    );
}

#[test]
fn range_source_caches_and_reads_ahead() {
    let blocks = CACHE_BLOCKS + 8;
    let data = body(BLOCK * blocks);
    let media = Media::new(Arc::clone(&data), true);
    let rig = Rig::new(&media);
    let source = rig.open().unwrap();

    // Reading block 0 again is a cache hit; it reads ahead blocks 1 and 2.
    assert_eq!(read(&source, 10, 100), data[10..110]);
    assert_eq!(read(&source, 5000, 100), data[5000..5100]);
    assert_eq!(media.block_requests(0), 1, "block 0 is cached");
    eventually("the read-ahead of blocks 1 and 2", || {
        media.block_requests(1) == 1 && media.block_requests(2) == 1
    });
    assert_eq!(media.block_requests(3), 0, "only two blocks ahead");
    // Reading them costs no request.
    assert_eq!(read(&source, BLOCK + 7, 64), data[BLOCK + 7..BLOCK + 71]);
    assert_eq!(
        read(&source, 2 * BLOCK, 64),
        data[2 * BLOCK..2 * BLOCK + 64]
    );
    eventually("the read-ahead settles", || media.block_requests(4) == 1);
    assert_eq!(media.block_requests(1), 1);
    assert_eq!(media.block_requests(2), 1);

    // Reading on through the file evicts the oldest blocks: block 0 is fetched again.
    for index in 3..blocks {
        assert_eq!(
            read(&source, index * BLOCK, 16),
            data[index * BLOCK..index * BLOCK + 16]
        );
    }
    eventually("the last read-ahead", || media.requests().len() >= blocks);
    assert_eq!(read(&source, 0, 16), data[..16]);
    assert_eq!(
        media.block_requests(0),
        2,
        "at most {CACHE_BLOCKS} blocks are kept"
    );
}

/// Quitting ends the runtime under a read-ahead: the reader waiting for that block gets an
/// error, and so does every later read, instead of holding the process until its exit limit.
#[test]
fn reads_end_when_the_runtime_stops_under_a_read_ahead() {
    let mut media = Media::new(body(BLOCK * 6), true);
    media.stalled = true;
    let rig = Rig::new(&media);
    let client = tokio::runtime::Runtime::new().unwrap();
    let source = HttpRangeSource::open(&rig.http, rig.url(), client.handle().clone()).unwrap();
    // Block 0 is cached; reading it starts the read-ahead of blocks 1 and 2.
    assert_eq!(read(&source, 0, 16).len(), 16);
    eventually("the read-ahead of block 1", || media.block_requests(1) == 1);

    let (results_tx, results) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // Block 1 is in flight when the runtime stops; block 4 is read ahead (by the read of
        // block 3) on a runtime already gone.
        for index in [1, 3, 4] {
            let result = source.read_at(index * BLOCK_SIZE, &mut [0; 16]);
            let _ = results_tx.send((index, result.is_err()));
        }
    });
    assert!(
        results.recv_timeout(Duration::from_millis(200)).is_err(),
        "the read waits for the read-ahead"
    );
    client.shutdown_timeout(Duration::from_secs(5));
    for index in [1, 3, 4] {
        assert_eq!(
            results.recv_timeout(Duration::from_secs(10)),
            Ok((index, true)),
            "the read of block {index} ends with an error"
        );
    }
}

#[test]
fn range_source_without_ranges_reads_whole_body_capped() {
    let data = body(BLOCK + 12_345);
    let media = Media::new(Arc::clone(&data), false);
    let rig = Rig::new(&media);
    let source = rig.open().unwrap();
    assert_eq!(source.len(), Some(data.len() as u64));
    assert_eq!(read(&source, 0, data.len()), *data);
    assert_eq!(read(&source, BLOCK + 5, 10), data[BLOCK + 5..BLOCK + 15]);
    assert_eq!(media.requests().len(), 1, "the body is read once");

    // Past the cap, the server that does not answer ranges is refused.
    let media = Media::new(body(5000), false);
    let rig = Rig::with_http(&media, MediaHttp::new().with_max_unranged_bytes(4096));
    assert!(matches!(rig.open(), Err(MediaSourceError::TooLarge)));
}

#[test]
fn range_source_refuses_foreign_hosts() {
    let media = Media::new(body(1000), true);
    let rig = Rig::new(&media);
    let foreign = MediaHttp::new();
    foreign.set_media_hosts([&Url::parse("https://media.example.invalid/media").unwrap()]);
    let result = HttpRangeSource::open(&foreign, rig.url(), rig.runtime.handle().clone());
    assert!(matches!(result, Err(MediaSourceError::ForeignHost)));
    // Another port on the same host is another origin.
    let other_port = MediaHttp::new();
    let mut origin = rig.url();
    origin.set_port(Some(1)).unwrap();
    other_port.set_media_hosts([&origin]);
    let result = HttpRangeSource::open(&other_port, rig.url(), rig.runtime.handle().clone());
    assert!(matches!(result, Err(MediaSourceError::ForeignHost)));
    // Not http(s).
    let result = HttpRangeSource::open(
        &rig.http,
        Url::parse("file:///etc/passwd").unwrap(),
        rig.runtime.handle().clone(),
    );
    assert!(result.is_err());
    // No media host known yet: nothing is allowed.
    let result = HttpRangeSource::open(&MediaHttp::new(), rig.url(), rig.runtime.handle().clone());
    assert!(matches!(result, Err(MediaSourceError::ForeignHost)));
    assert!(
        media.requests().is_empty(),
        "no request left for a refused URL"
    );
}

#[test]
fn range_source_expired_url_is_a_status_error() {
    let mut media = Media::new(body(1000), true);
    media.status = Some(404);
    let rig = Rig::new(&media);
    let error = rig.open().unwrap_err();
    assert!(matches!(error, MediaSourceError::Status(404)));
    assert!(error.is_expired_url());
    assert!(!MediaSourceError::TooLarge.is_expired_url());
}

/// Everything `flaxative_platform` logs, from every thread.
fn captured_logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn range_source_never_logs_the_url() {
    let logs = captured_logs();
    let data = body(BLOCK * 3);
    let media = Media::new(Arc::clone(&data), true);
    let rig = Rig::new(&media);
    let source = rig.open().unwrap();
    let _ = read(&source, BLOCK * 2, 100);
    let debug = format!("{source:?}");

    let mut broken = Media::new(body(10), true);
    broken.status = Some(403);
    let broken_rig = Rig::new(&broken);
    let error = broken_rig.open().unwrap_err();
    let refused = HttpRangeSource::open(&MediaHttp::new(), rig.url(), rig.runtime.handle().clone())
        .unwrap_err();
    // A server that is gone: a network error, whose text must not carry the URL either.
    let gone = {
        let http = MediaHttp::new();
        let url =
            Url::parse("http://127.0.0.1:9/attachments/1/2/x.mp4?ex=1&is=1&hm=5ecre7").unwrap();
        http.set_media_hosts([&url]);
        HttpRangeSource::open(&http, url, rig.runtime.handle().clone()).unwrap_err()
    };
    drop(source);

    let logs = String::from_utf8_lossy(&logs.lock().unwrap()).into_owned();
    for text in [
        logs.as_str(),
        debug.as_str(),
        &error.to_string(),
        &format!("{error:?}"),
        &refused.to_string(),
        &gone.to_string(),
        &format!("{gone:?}"),
    ] {
        assert!(!text.contains("5ecre7"), "a signature leaked: {text}");
        assert!(
            !text.contains("/attachments/"),
            "a media path leaked: {text}"
        );
    }
}
