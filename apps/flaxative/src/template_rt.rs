//! The template lookup of "Import Discord template" (#1533): carries out
//! `ApiRequest::FetchTemplate` through `flaxative_platform::template`, with the one
//! [`TemplateHttp`] of the client (its own `reqwest` client: never the API client, so no
//! token, cookie or Fluxer user agent can ride along) and the [`TemplateEndpoint`]: Discord's
//! API, or with `--devserver` the devserver's loopback copy, so the flow is tried end to end
//! without leaving the machine. Nothing here logs the code or the document.

use std::sync::Arc;

use flaxative_platform::template::{
    ReqwestTemplateHttp, TemplateEndpoint, TemplateHttp, fetch_template,
};
use fluxer_proto::models::{
    StatusEvent, StatusPage, TemplateCode, TemplateDocument, TemplateFetchError,
};

/// A status summary is tiny public JSON; keep its response and parse work bounded.
const MAX_STATUS_SUMMARY_BYTES: usize = 256 * 1024;

/// Where and how template documents are fetched. Cheap to clone.
#[derive(Clone)]
pub struct TemplateLookup {
    http: Arc<dyn TemplateHttp>,
    endpoint: TemplateEndpoint,
}

impl TemplateLookup {
    /// `http` asking `endpoint`.
    #[must_use]
    pub fn new(http: Arc<dyn TemplateHttp>, endpoint: TemplateEndpoint) -> Self {
        Self { http, endpoint }
    }

    /// The real lookup: Discord's API, through [`ReqwestTemplateHttp`].
    #[must_use]
    pub fn discord() -> Self {
        Self::new(
            Arc::new(ReqwestTemplateHttp::new()),
            TemplateEndpoint::discord(),
        )
    }

    /// Fetches and reads the template `code`: one `GET`, nothing else.
    pub(crate) async fn fetch(
        &self,
        code: &TemplateCode,
    ) -> Result<TemplateDocument, TemplateFetchError> {
        fetch_template(self.http.as_ref(), &self.endpoint, code).await
    }

    /// Fetches one configured public summary without the account API client, credentials,
    /// cookies, or redirects. `None` means transport, status, size, or format refusal.
    pub(crate) async fn status_events(&self, page: &StatusPage) -> Option<Vec<StatusEvent>> {
        let format = page.format?;
        let url = page.summary_url()?;
        let answer = self.http.get(url, MAX_STATUS_SUMMARY_BYTES).await.ok()?;
        if answer.status != 200 || answer.body.len() > MAX_STATUS_SUMMARY_BYTES {
            return None;
        }
        format.events(&answer.body)
    }
}

impl std::fmt::Debug for TemplateLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TemplateLookup")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod status_page_tests {
    use super::*;
    use flaxative_platform::template::{HttpAnswer, HttpFailure};
    use futures_util::future::BoxFuture;
    use std::sync::Mutex;
    use url::Url;

    #[derive(Clone)]
    struct FakeHttp {
        answer: Result<HttpAnswer, HttpFailure>,
        calls: Arc<Mutex<Vec<(Url, usize)>>>,
    }

    impl TemplateHttp for FakeHttp {
        fn get(
            &self,
            url: Url,
            max_bytes: usize,
        ) -> BoxFuture<'static, Result<HttpAnswer, HttpFailure>> {
            self.calls.lock().expect("calls").push((url, max_bytes));
            let answer = self.answer.clone();
            Box::pin(async move { answer })
        }
    }

    fn page() -> StatusPage {
        StatusPage {
            url: Url::parse("https://status.example.org/updates/").expect("status URL"),
            format: Some(fluxer_proto::models::StatusPageFormat::Fluxer),
        }
    }

    fn lookup(
        answer: Result<HttpAnswer, HttpFailure>,
    ) -> (TemplateLookup, Arc<Mutex<Vec<(Url, usize)>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let http = FakeHttp {
            answer,
            calls: Arc::clone(&calls),
        };
        let lookup = TemplateLookup::new(Arc::new(http), TemplateEndpoint::discord());
        (lookup, calls)
    }

    #[tokio::test]
    async fn reads_only_the_selected_public_summary_with_a_small_cap() {
        let (lookup, calls) = lookup(Ok(HttpAnswer {
            status: 200,
            retry_after: None,
            body: br#"{"status":{"indicator":"none"},"events":[]}"#.to_vec(),
        }));
        assert_eq!(lookup.status_events(&page()).await, Some(Vec::new()));
        assert_eq!(
            *calls.lock().expect("calls"),
            vec![(
                Url::parse("https://status.example.org/updates/api/summary.json")
                    .expect("summary URL"),
                MAX_STATUS_SUMMARY_BYTES,
            )]
        );
    }

    #[tokio::test]
    async fn reads_the_instatus_legacy_summary_shape_at_its_legacy_path() {
        let (lookup, calls) = lookup(Ok(HttpAnswer {
            status: 200,
            retry_after: None,
            body: br#"{"page":{"status":"UP"},"activeIncidents":[],"activeMaintenances":[]}"#.to_vec(),
        }));
        let page = StatusPage {
            format: Some(fluxer_proto::models::StatusPageFormat::Instatus),
            ..page()
        };
        assert_eq!(lookup.status_events(&page).await, Some(Vec::new()));
        assert_eq!(
            calls.lock().expect("calls")[0].0.as_str(),
            "https://status.example.org/updates/summary.json"
        );
    }

    #[tokio::test]
    async fn status_errors_oversize_and_malformed_json_stay_link_only() {
        for answer in [
            Err(HttpFailure::Network),
            Err(HttpFailure::TooLarge),
            Ok(HttpAnswer {
                status: 302,
                retry_after: None,
                body: Vec::new(),
            }),
            Ok(HttpAnswer {
                status: 200,
                retry_after: None,
                body: vec![b'x'; MAX_STATUS_SUMMARY_BYTES + 1],
            }),
            Ok(HttpAnswer {
                status: 200,
                retry_after: None,
                body: b"not json".to_vec(),
            }),
        ] {
            let (lookup, _) = lookup(answer);
            assert_eq!(lookup.status_events(&page()).await, None);
        }
    }
}
