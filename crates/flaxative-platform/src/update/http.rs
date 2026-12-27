//! The feed client (update §5.1): one HTTP client for the channel manifests and the asset
//! downloads. No auth header and no cookies, ever; redirects only within the origin of the
//! request (Forgejo answers a release download with a 302 to `/attachments/<uuid>` on the same
//! host).

use std::time::Duration;

use fluxer_proto::update::{Channel, Manifest, ManifestError, parse_manifest};
use reqwest::redirect;
use url::Url;

/// A loopback sentinel used only when Aurora has no feed configured. The app runtime must
/// report the feed unavailable and never request this URL or pass it to an installer.
pub const FEED_BASE: &str = "http://127.0.0.1:0/updates-unconfigured";

/// The largest manifest read; a bigger body is refused unread.
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;

/// How long connecting may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a read may wait for the next bytes.
pub const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest a manifest request may take in all (connect, answer and body), so the check
/// made just before an install never keeps the user waiting long (#744).
pub const MANIFEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The most redirects followed for one request.
const MAX_REDIRECTS: usize = 5;

/// Why a channel manifest could not be read. No variant carries a URL.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FeedError {
    /// The channel has no feed file (yet): `stable` before the first promotion.
    #[error("the channel has no release yet")]
    NotPublished,
    /// The server answered with this status (a redirect off the feed's origin included).
    #[error("the update server answered {0}")]
    Http(u16),
    /// No answer: offline, refused, timed out, TLS.
    #[error("the update server could not be reached")]
    Network,
    /// The manifest is larger than [`MAX_MANIFEST_BYTES`].
    #[error("the update manifest is too large")]
    TooLarge,
    /// The manifest breaks the rules of update §3.2.
    #[error("the update manifest is invalid: {0}")]
    Manifest(ManifestError),
}

/// Where a client may fetch from (read aloud Decision 6): the hosts it may request and be
/// redirected to, and whether only HTTPS is allowed. An entry starting with `.` allows every
/// subdomain of what follows (`.hf.co`: `us.aws.cdn.hf.co`), never the bare domain itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostPolicy {
    pub hosts: &'static [&'static str],
    pub https_only: bool,
}

impl HostPolicy {
    /// Whether `url` is on the list (and HTTPS, when required).
    #[must_use]
    pub fn allows(&self, url: &Url) -> bool {
        if self.https_only && url.scheme() != "https" {
            return false;
        }
        if !matches!(url.scheme(), "https" | "http") {
            return false;
        }
        let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
            return false;
        };
        self.hosts
            .iter()
            .any(|entry| match entry.strip_prefix('.') {
                Some(domain) => host
                    .strip_suffix(domain)
                    .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.')),
                None => host == *entry,
            })
    }
}

/// The natural voice's download (read aloud spec §7.4, spike §6): Hugging Face, which
/// answers `resolve/` with a 302 to a regional host of its own CDN domain `hf.co`
/// (`us.aws.cdn.hf.co` here); HTTPS only.
pub const NATURAL_VOICE_HOSTS: HostPolicy = HostPolicy {
    hosts: &["huggingface.co", ".hf.co"],
    https_only: true,
};

/// The HTTP client of the updater. Cheap to clone (one connection pool).
#[derive(Debug, Clone)]
pub struct UpdateHttp {
    client: reqwest::Client,
    manifest_timeout: Duration,
    /// The natural voice's allow-list; `None` for the updater (same-origin redirects only).
    hosts: Option<HostPolicy>,
}

impl UpdateHttp {
    /// A client sending `user_agent` (the API client's, `fluxer_api::USER_AGENT`), with
    /// [`CONNECT_TIMEOUT`] and [`READ_TIMEOUT`], no cookie store, and a redirect policy that
    /// follows only redirects to the origin of the first request.
    ///
    /// # Panics
    ///
    /// If the TLS backend cannot be initialised, as `reqwest::Client::new` does.
    #[must_use]
    pub fn new(user_agent: &str) -> Self {
        let policy = redirect::Policy::custom(|attempt| {
            let same_origin = attempt
                .previous()
                .first()
                .is_some_and(|first| first.origin() == attempt.url().origin());
            if same_origin && attempt.previous().len() <= MAX_REDIRECTS {
                attempt.follow()
            } else {
                tracing::warn!("update request redirected off its origin; not followed");
                attempt.stop()
            }
        });
        let client = reqwest::Client::builder()
            .user_agent(user_agent)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .redirect(policy)
            .build()
            .expect("the TLS backend initialises");
        Self {
            client,
            manifest_timeout: MANIFEST_TIMEOUT,
            hosts: None,
        }
    }

    /// A client for downloads from the hosts of `policy` only (read aloud Decision 6): the
    /// first URL must be on the list ([`UpdateHttp::allows`]; the downloader refuses it
    /// before any request otherwise), a redirect is followed only to a listed host (HTTPS if
    /// the policy says so), no cookies are kept and no `Referer` is sent. The updater keeps
    /// [`UpdateHttp::new`].
    ///
    /// # Panics
    ///
    /// If the TLS backend cannot be initialised, as `reqwest::Client::new` does.
    #[must_use]
    pub fn with_hosts(user_agent: &str, policy: HostPolicy) -> Self {
        let redirects = redirect::Policy::custom(move |attempt| {
            if policy.allows(attempt.url()) && attempt.previous().len() <= MAX_REDIRECTS {
                attempt.follow()
            } else {
                // The host only (never the path or query): which one to add to the list if a
                // CDN moved (read aloud review M7).
                tracing::warn!(
                    host = attempt.url().host_str().unwrap_or("?"),
                    "download redirected to a host off its list; not followed"
                );
                attempt.stop()
            }
        });
        let client = reqwest::Client::builder()
            .user_agent(user_agent)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .redirect(redirects)
            .referer(false)
            .build()
            .expect("the TLS backend initialises");
        Self {
            client,
            manifest_timeout: MANIFEST_TIMEOUT,
            hosts: Some(policy),
        }
    }

    /// Whether this client may request `url` first: always for the updater's client, only a
    /// listed host for one made by [`UpdateHttp::with_hosts`].
    #[must_use]
    pub fn allows(&self, url: &Url) -> bool {
        self.hosts.is_none_or(|policy| policy.allows(url))
    }

    /// The same client with another total time limit for manifest requests than
    /// [`MANIFEST_TIMEOUT`] (tests).
    #[must_use]
    pub fn with_manifest_timeout(mut self, limit: Duration) -> Self {
        self.manifest_timeout = limit;
        self
    }

    pub(crate) fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// Fetches and validates `<feed_base>/<channel>.json`.
    ///
    /// # Errors
    ///
    /// See [`FeedError`]; a 404 is [`FeedError::NotPublished`]; taking longer than
    /// [`MANIFEST_TIMEOUT`] in all is [`FeedError::Network`].
    pub async fn fetch_manifest(
        &self,
        feed_base: &Url,
        channel: Channel,
    ) -> Result<Manifest, FeedError> {
        let url = feed_url(feed_base, channel)?;
        let mut response = self
            .client
            .get(url.clone())
            .timeout(self.manifest_timeout)
            .send()
            .await
            .map_err(|_| FeedError::Network)?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(FeedError::NotPublished);
        }
        if !status.is_success() {
            return Err(FeedError::Http(status.as_u16()));
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_MANIFEST_BYTES as u64)
        {
            return Err(FeedError::TooLarge);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| FeedError::Network)? {
            if body.len() + chunk.len() > MAX_MANIFEST_BYTES {
                return Err(FeedError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        // The manifest's asset URLs must stay on the origin of the feed file it came from.
        parse_manifest(&body, &url, channel).map_err(FeedError::Manifest)
    }
}

/// `<feed_base>/<channel>.json`, whether or not the base ends with a slash.
fn feed_url(feed_base: &Url, channel: Channel) -> Result<Url, FeedError> {
    let mut url = feed_base.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.path_segments_mut()
        .map_err(|()| FeedError::Network)?
        .pop_if_empty()
        .push(&format!("{channel}.json"));
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_url_appends_the_channel_file() {
        for base in [FEED_BASE, &format!("{FEED_BASE}/")] {
            let base = Url::parse(base).expect("url");
            assert_eq!(
                feed_url(&base, Channel::Stable).expect("url").as_str(),
                format!("{FEED_BASE}/stable.json")
            );
        }
    }
}
