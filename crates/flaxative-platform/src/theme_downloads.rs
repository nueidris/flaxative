//! Downloads of the pictures a CSS theme links to: [`ThemeDownloads`] implements
//! `flaxative_ui::user_theme::Downloads`.
//!
//! The address comes from a file somebody else may have written, so the request is kept away
//! from the user's own network: a name that leads to an address which is not on the public
//! internet is not connected to, and a redirect is followed only on the same server. There are
//! no cookies, no token and no `Referer`. No address is logged.
//!
//! No proxy is used, unlike everywhere else in the client: a proxy resolves the names itself,
//! so nothing here could tell where a name leads. Where the web is only reached through one,
//! the download fails and the user chooses a file instead.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use flaxative_core::voice::SoundBytes;
use flaxative_ui::user_theme::{DownloadError, Downloads, may_download};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, ClientBuilder, redirect};
use tokio::runtime::Handle;
use url::Url;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a read may wait for the next bytes.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a download may take in all.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_REDIRECTS: usize = 5;

/// Downloads run on the tokio runtime it was created on.
#[derive(Clone, Debug)]
pub struct ThemeDownloads {
    client: Client,
    runtime: Option<Handle>,
}

impl ThemeDownloads {
    /// Create it inside the application's tokio runtime.
    ///
    /// # Panics
    ///
    /// If the TLS backend cannot be initialised, as `reqwest::Client::new` does.
    #[must_use]
    pub fn new(user_agent: &str) -> Self {
        let client = client(PublicOnly).user_agent(user_agent).https_only(true);
        Self {
            client: client.build().expect("the TLS backend initialises"),
            runtime: Handle::try_current().ok(),
        }
    }
}

fn client(resolver: impl Resolve + 'static) -> ClientBuilder {
    let same_server = redirect::Policy::custom(|attempt| {
        let first = attempt.previous().first();
        let same = first.is_some_and(|first| first.origin() == attempt.url().origin());
        if same && attempt.previous().len() <= MAX_REDIRECTS {
            attempt.follow()
        } else {
            attempt.stop()
        }
    });
    Client::builder()
        .no_proxy()
        .dns_resolver(Arc::new(resolver))
        .redirect(same_server)
        .referer(false)
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
}

impl Downloads for ThemeDownloads {
    fn download(
        &self,
        address: Url,
        limit: usize,
    ) -> Pin<Box<dyn Future<Output = Result<SoundBytes, DownloadError>> + Send + 'static>> {
        let Self { client, runtime } = self.clone();
        Box::pin(async move {
            if !may_download(&address) {
                return Err(DownloadError::Refused);
            }
            let runtime = runtime
                .or_else(|| Handle::try_current().ok())
                .ok_or(DownloadError::Failed)?;
            runtime
                .spawn(async move { fetch(&client, address, limit).await })
                .await
                .map_err(|_| DownloadError::Failed)?
        })
    }
}

async fn fetch(client: &Client, address: Url, limit: usize) -> Result<SoundBytes, DownloadError> {
    let mut response = client.get(address).send().await.map_err(failed)?;
    let status = response.status();
    if status.is_redirection() {
        return Err(DownloadError::Refused);
    }
    if !status.is_success() {
        return Err(DownloadError::Status(status.as_u16()));
    }
    let announced = response.content_length();
    if announced.is_some_and(|length| length > limit as u64) {
        return Err(DownloadError::TooLarge);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if bytes.len() + chunk.len() > limit {
            return Err(DownloadError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes.into())
}

fn failed(error: reqwest::Error) -> DownloadError {
    tracing::debug!(error = %error.without_url(), "a theme's picture was not downloaded");
    DownloadError::Failed
}

/// The system's resolver, without the addresses that are not on the public internet. The
/// connection goes to what it answers, so a name cannot lead elsewhere after the check.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<SocketAddr> = found.filter(|found| is_public(found.ip())).collect();
            if public.is_empty() {
                return Err(io::Error::other("the name leads to no public address").into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

/// Without the special-purpose blocks of RFC 6890.
fn is_public_v4(address: Ipv4Addr) -> bool {
    let special = address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_documentation()
        || address.is_multicast()
        || matches!(
            address.octets(),
            [0, ..] | [100, 64..=127, ..] | [192, 0, 0, _] | [198, 18..=19, ..] | [240..=255, ..]
        );
    !special
}

/// Global unicast, without its special-purpose blocks. An address that stands for an IPv4 one
/// is judged by that.
fn is_public_v6(address: Ipv6Addr) -> bool {
    let [.., high, low] = address.segments();
    let embedded = || {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        Ipv4Addr::new(a, b, c, d)
    };
    match address.segments() {
        [0, 0, 0, 0, 0, 0xffff, ..] | [0x64, 0xff9b, 0, 0, 0, 0, ..] => is_public_v4(embedded()),
        // Protocol assignments, documentation, 6to4, documentation.
        [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..] => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    /// Every name leads to this machine.
    struct Here;

    impl Resolve for Here {
        fn resolve(&self, _name: Name) -> Resolving {
            let here = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
            Box::pin(async move { Ok(Box::new([here].into_iter()) as Addrs) })
        }
    }

    async fn answer(server: &MockServer, at: &str, answer: ResponseTemplate) {
        Mock::given(path(at))
            .respond_with(answer)
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn a_picture_is_read_up_to_the_limit_and_from_its_own_server() {
        let server = MockServer::start().await;
        let port = server.address().port();
        let ok = |bytes: &[u8]| ResponseTemplate::new(200).set_body_bytes(bytes);
        let to = |to: &str| ResponseTemplate::new(302).insert_header("location", to);
        answer(&server, "/a.png", ok(b"picture")).await;
        answer(&server, "/moved", to("/a.png")).await;
        let away = format!("http://b.example:{port}/a.png");
        answer(&server, "/away", to(&away)).await;
        answer(&server, "/round", to("/round")).await;
        answer(&server, "/gone", ResponseTemplate::new(404)).await;

        let client = client(Here).build().expect("a client");
        let get = async |at: &str, limit| {
            let address = format!("http://a.example:{port}{at}");
            let address = Url::parse(&address).expect("an address");
            fetch(&client, address, limit).await
        };
        let picture = Ok(b"picture".to_vec().into());
        assert_eq!(get("/a.png", 7).await, picture);
        assert_eq!(get("/moved", 7).await, picture);
        assert_eq!(get("/a.png", 6).await, Err(DownloadError::TooLarge));
        assert_eq!(get("/away", 7).await, Err(DownloadError::Refused));
        assert_eq!(get("/round", 7).await, Err(DownloadError::Refused));
        assert_eq!(get("/gone", 7).await, Err(DownloadError::Status(404)));

        let asked = server.received_requests().await.expect("the requests");
        for request in &asked {
            assert_eq!(request.headers["host"], format!("a.example:{port}"));
            for private in ["referer", "cookie", "authorization"] {
                assert!(!request.headers.contains_key(private), "{private}");
            }
        }
    }

    #[tokio::test]
    async fn the_users_own_network_is_not_reached() {
        let name = "localhost".parse().expect("a name");
        assert!(PublicOnly.resolve(name).await.is_err());

        let downloads = ThemeDownloads::new("test");
        for address in [
            "http://a.example/b.png",
            "https://127.0.0.1/b.png",
            "https://a.example:8443/b.png",
        ] {
            let address = Url::parse(address).expect("an address");
            let answer = downloads.download(address, 10).await;
            assert_eq!(answer, Err(DownloadError::Refused));
        }
    }

    #[test]
    fn only_addresses_of_the_public_internet_are_public() {
        let public = |text: &str| is_public(text.parse().expect(text));
        for yes in [
            "1.1.1.1",
            "100.128.0.1",
            "172.32.0.1",
            "2606:4700:4700::1111",
            "::ffff:1.1.1.1",
            "64:ff9b::101:101",
        ] {
            assert!(public(yes), "{yes}");
        }
        for no in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.0.0.1",
            "192.168.1.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
            "2002:7f00:1::",
        ] {
            assert!(!public(no), "{no}");
        }
    }
}
