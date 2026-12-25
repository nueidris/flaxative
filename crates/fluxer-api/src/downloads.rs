//! Downloading a file of any size chunk by chunk (an attachment the user saves).

use std::time::Duration;

use bytes::Bytes;

use crate::client::{ApiClient, CONNECT_TIMEOUT, USER_AGENT};
use crate::error::{ApiError, Result};

/// How long a download may go without receiving anything before it fails.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// A response whose body is still arriving ([`ApiClient::download_media`]). Dropping it ends
/// the download.
#[derive(Debug)]
pub struct MediaDownload {
    response: reqwest::Response,
}

impl MediaDownload {
    /// The next bytes, or `None` once the whole file arrived. A connection that ends before the
    /// announced length, or stays silent for a minute, is [`ApiError::Transport`].
    pub async fn chunk(&mut self) -> Result<Option<Bytes>> {
        self.response
            .chunk()
            .await
            .map_err(|error| ApiError::Transport(error.without_url()))
    }
}

impl ApiClient {
    /// Starts downloading the file at `url`. Unlike [`fetch_media`](Self::fetch_media) it has
    /// no size cap and no limit on the total time, so the caller must not collect the chunks in
    /// memory. The rest is the same: no token, no `X-Fluxer-*` headers, redirects followed to
    /// any origin, no retry, not shown to the [`Observer`](crate::Observer).
    pub async fn download_media(&self, url: &str) -> Result<MediaDownload> {
        let response = self
            .downloads
            .get(url)
            .send()
            .await
            .map_err(|error| ApiError::Transport(error.without_url()))?;
        let status = response.status();
        if !status.is_success() {
            tracing::debug!(%status, "media download failed");
            return Err(ApiError::from_response(status, response.headers(), &[]));
        }
        Ok(MediaDownload { response })
    }
}

/// The client of [`ApiClient::download_media`].
pub(crate) fn download_client() -> reqwest::Client {
    client_with_idle_timeout(IDLE_TIMEOUT)
}

fn client_with_idle_timeout(idle: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(idle)
        .build()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use url::Url;
    use uuid::Uuid;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::MAX_MEDIA_BYTES;

    fn api(idle: Duration) -> ApiClient {
        let mut api = ApiClient::new(Url::parse("http://127.0.0.1/").expect("a URL"), Uuid::nil());
        api.downloads = client_with_idle_timeout(idle);
        api
    }

    /// A server announcing `announced` bytes, sending one byte every `every`, `sent` times, and
    /// then keeping the connection open (`stall`) or closing it.
    async fn trickling(announced: usize, sent: usize, every: Duration, stall: bool) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let _ = stream.read(&mut [0_u8; 4096]).await;
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {announced}\r\n\r\n");
            stream.write_all(head.as_bytes()).await.expect("head");
            for _ in 0..sent {
                tokio::time::sleep(every).await;
                stream.write_all(b"x").await.expect("a byte");
            }
            if stall {
                std::future::pending::<()>().await;
            }
        });
        format!("http://{address}/file.bin?hm=signature")
    }

    /// Reads to the end: how many bytes arrived.
    async fn drain(mut download: MediaDownload) -> Result<usize> {
        let mut total = 0;
        while let Some(chunk) = download.chunk().await? {
            total += chunk.len();
        }
        Ok(total)
    }

    #[tokio::test]
    async fn a_file_over_the_in_memory_cap_arrives_whole() {
        let size = MAX_MEDIA_BYTES + 1;
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/big.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![7_u8; size]))
            .mount(&server)
            .await;
        let url = format!("{}/big.zip", server.uri());
        let download = api(IDLE_TIMEOUT)
            .download_media(&url)
            .await
            .expect("started");
        assert_eq!(drain(download).await.expect("whole"), size);
    }

    #[tokio::test]
    async fn a_slow_file_may_take_longer_than_the_idle_timeout() {
        let idle = Duration::from_secs(1);
        let url = trickling(8, 8, Duration::from_millis(200), false).await;
        let started = Instant::now();
        let download = api(idle).download_media(&url).await.expect("started");
        assert_eq!(drain(download).await.expect("whole"), 8);
        assert!(started.elapsed() > idle);
    }

    #[tokio::test]
    async fn a_silent_connection_times_out_without_naming_the_url() {
        let url = trickling(8, 1, Duration::ZERO, true).await;
        let download = api(Duration::from_millis(200))
            .download_media(&url)
            .await
            .expect("started");
        let error = drain(download).await.expect_err("stalled");
        assert!(
            matches!(&error, ApiError::Transport(error) if error.is_timeout()),
            "{error:?}"
        );
        assert!(!format!("{error:?}").contains("signature"), "{error:?}");
    }

    #[tokio::test]
    async fn a_connection_closed_early_is_an_error() {
        let url = trickling(8, 3, Duration::ZERO, false).await;
        let download = api(IDLE_TIMEOUT)
            .download_media(&url)
            .await
            .expect("started");
        let error = drain(download).await.expect_err("truncated");
        assert!(matches!(error, ApiError::Transport(_)), "{error:?}");
    }
}
