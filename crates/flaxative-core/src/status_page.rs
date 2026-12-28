//! What the instance's public status page says ([`WellKnown::status_page`], upstream #4965).
//!
//! While the account is signed in and the page has a summary this client reads, the summary is
//! asked for every [`POLL`]; a failure doubles the wait, up to [`POLL_MAX`]. An answer counts
//! only for the request on its way, so one asked for another instance, or before a logout, is
//! dropped. A page that cannot be read shows nothing: it is a link, never an incident.
//!
//! [`WellKnown::status_page`]: fluxer_proto::WellKnown::status_page

use std::cmp::Reverse;
use std::time::Duration;

use fluxer_proto::Timestamp;
use fluxer_proto::models::{
    StatusEvent, StatusEventKind, StatusEventPhase, StatusPage, StatusPageFormat,
};
use url::Url;

use crate::effect::{ApiRequest, Effects};
use crate::ids::{EffectId, TimerId};

pub const POLL: Duration = Duration::from_secs(5 * 60);
pub const POLL_MAX: Duration = Duration::from_secs(60 * 60);
/// How long before its start a scheduled maintenance is announced.
pub const ANNOUNCED_BEFORE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, Default)]
pub struct StatusWatch {
    page: Option<StatusPage>,
    /// Most pressing first.
    notices: Vec<StatusEvent>,
    request: Option<EffectId>,
    timer: Option<TimerId>,
    failures: u32,
}

/// The most pressing event of the status page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusNotice<'a> {
    pub event: &'a StatusEvent,
    /// The event's own page, else the status page.
    pub link: &'a Url,
    /// How many other events the page lists.
    pub more: usize,
}

impl StatusWatch {
    /// The status page's address, whether or not it can be read.
    #[must_use]
    pub fn link(&self) -> Option<&Url> {
        self.page.as_ref().map(|page| &page.url)
    }

    #[must_use]
    pub fn notice(&self) -> Option<StatusNotice<'_>> {
        let event = self.notices.first()?;
        Some(StatusNotice {
            event,
            link: event.url.as_ref().or_else(|| self.link())?,
            more: self.notices.len() - 1,
        })
    }

    pub(crate) fn set_page(&mut self, page: Option<StatusPage>) {
        if self.page != page {
            self.stop();
            self.page = page;
        }
    }

    /// Asks for the summary when one is due, and forgets everything read once signed out.
    pub(crate) fn sync(&mut self, signed_in: bool, effects: &mut Effects<'_>) {
        let readable = self
            .page
            .as_ref()
            .filter(|page| signed_in && page.format.is_some());
        let Some(page) = readable else {
            self.stop();
            return;
        };
        if self.request.is_none() && self.timer.is_none() {
            let page = page.clone();
            self.request = Some(effects.api(ApiRequest::FetchStatusPage { page }));
        }
    }

    pub(crate) fn owns_timer(&self, id: TimerId) -> bool {
        self.timer == Some(id)
    }

    /// The wait is over: the next [`sync`](Self::sync) asks again.
    pub(crate) fn timer_fired(&mut self) {
        self.timer = None;
    }

    /// `events` is `None` when the page could not be read. Whether `id` was the request on its
    /// way; any other is ignored.
    pub(crate) fn answered(
        &mut self,
        id: EffectId,
        events: Option<&[StatusEvent]>,
        now: Timestamp,
        effects: &mut Effects<'_>,
    ) -> bool {
        if self.request != Some(id) {
            return false;
        }
        self.request = None;
        let wait = if let Some(events) = events {
            self.failures = 0;
            self.notices = notices(events, now);
            POLL
        } else {
            self.notices.clear();
            let wait = POLL.saturating_mul(2 << self.failures.min(4)).min(POLL_MAX);
            self.failures = self.failures.saturating_add(1);
            wait
        };
        self.timer = Some(effects.schedule(wait));
        true
    }

    fn stop(&mut self) {
        let page = self.page.take();
        *self = Self {
            page,
            ..Self::default()
        };
    }
}

fn notices(events: &[StatusEvent], now: Timestamp) -> Vec<StatusEvent> {
    let mut shown: Vec<_> = events
        .iter()
        .filter(|event| is_shown(event, now))
        .cloned()
        .collect();
    shown.sort_by_key(|event| {
        let order = match (event.phase, event.kind) {
            (StatusEventPhase::Ongoing, StatusEventKind::Incident) => 0,
            (StatusEventPhase::Ongoing, StatusEventKind::Maintenance) => 1,
            (StatusEventPhase::Scheduled, _) => 2,
        };
        (order, Reverse(event.impact), event.starts)
    });
    shown
}

fn is_shown(event: &StatusEvent, now: Timestamp) -> bool {
    if event.phase == StatusEventPhase::Ongoing {
        return true;
    }
    let Some(starts) = event.starts else {
        return false;
    };
    let ahead = i64::try_from(ANNOUNCED_BEFORE.as_millis()).unwrap_or(i64::MAX);
    event.kind == StatusEventKind::Maintenance
        && now < event.ends.unwrap_or(starts)
        && starts.unix_millis().saturating_sub(now.unix_millis()) <= ahead
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluxer_proto::models::StatusImpact;
    use crate::effect::Effect;

    fn page(url: &str, format: Option<fluxer_proto::models::StatusPageFormat>) -> StatusPage {
        StatusPage {
            url: Url::parse(url).expect("status URL"),
            format,
        }
    }

    fn events() -> Vec<StatusEvent> {
        StatusPageFormat::Fluxer
            .events(
                br#"{"status":{"indicator":"minor"},"events":[{"type":"incident","status":"investigating","impact":"major","name":"API trouble"}]}"#,
            )
            .expect("summary")
    }

    #[test]
    fn link_only_formats_do_not_poll_and_keep_the_public_link() {
        let mut watch = StatusWatch::default();
        watch.set_page(Some(page("https://status.example.org", None)));
        let mut next = 1;
        let mut effects = Effects::new(&mut next);
        watch.sync(true, &mut effects);
        assert!(effects.finish().is_empty());
        assert_eq!(watch.link().map(Url::as_str), Some("https://status.example.org/"));
        assert!(watch.notice().is_none());
    }

    #[test]
    fn a_readable_page_waits_until_sign_in_before_polling() {
        let mut watch = StatusWatch::default();
        watch.set_page(Some(page(
            "https://status.example.org",
            Some(StatusPageFormat::Fluxer),
        )));
        let mut next = 1;
        let mut effects = Effects::new(&mut next);
        watch.sync(false, &mut effects);
        assert!(effects.finish().is_empty());
        assert!(watch.link().is_some());
    }

    #[test]
    fn changed_instance_drops_a_stale_summary_and_the_new_one_can_show_a_notice() {
        let mut watch = StatusWatch::default();
        watch.set_page(Some(page(
            "https://one.example.org/status",
            Some(StatusPageFormat::Fluxer),
        )));
        let mut next = 1;
        let first = {
            let mut effects = Effects::new(&mut next);
            watch.sync(true, &mut effects);
            match effects.finish().as_slice() {
                [Effect::Api {
                    id,
                    req: ApiRequest::FetchStatusPage { .. },
                }] => *id,
                effects => panic!("unexpected effects: {effects:?}"),
            }
        };
        watch.set_page(Some(page(
            "https://two.example.org/status",
            Some(StatusPageFormat::Fluxer),
        )));
        let old_events = events();
        let mut effects = Effects::new(&mut next);
        let now = Timestamp::from_unix_millis(0).expect("timestamp");
        assert!(!watch.answered(first, Some(&old_events), now, &mut effects));
        assert!(watch.notice().is_none());
        watch.sync(true, &mut effects);
        let current = match effects.finish().as_slice() {
            [Effect::Api {
                id,
                req: ApiRequest::FetchStatusPage { page },
            }] => {
                assert_eq!(page.url.as_str(), "https://two.example.org/status");
                *id
            }
            effects => panic!("unexpected effects: {effects:?}"),
        };
        let mut effects = Effects::new(&mut next);
        assert!(watch.answered(current, Some(&old_events), now, &mut effects));
        assert_eq!(
            watch.notice().map(|notice| notice.event.name.as_str()),
            Some("API trouble")
        );
        assert!(matches!(
            effects.finish().as_slice(),
            [Effect::Schedule { after, .. }] if *after == POLL
        ));
    }

    #[test]
    fn failures_clear_notices_and_back_off_before_retry() {
        let mut watch = StatusWatch::default();
        watch.set_page(Some(page(
            "https://status.example.org",
            Some(StatusPageFormat::Fluxer),
        )));
        let mut next = 1;
        let request = {
            let mut effects = Effects::new(&mut next);
            watch.sync(true, &mut effects);
            match effects.finish().as_slice() {
                [Effect::Api { id, .. }] => *id,
                effects => panic!("unexpected effects: {effects:?}"),
            }
        };
        let now = Timestamp::from_unix_millis(0).expect("timestamp");
        let mut effects = Effects::new(&mut next);
        assert!(watch.answered(request, Some(&events()), now, &mut effects));
        let _ = effects.finish();
        assert!(watch.notice().is_some());

        let request = {
            let mut effects = Effects::new(&mut next);
            watch.timer_fired();
            watch.sync(true, &mut effects);
            match effects.finish().as_slice() {
                [Effect::Api { id, .. }] => *id,
                effects => panic!("unexpected effects: {effects:?}"),
            }
        };
        let mut effects = Effects::new(&mut next);
        assert!(watch.answered(request, None, now, &mut effects));
        assert!(watch.notice().is_none());
        assert!(watch.link().is_some());
        assert!(matches!(
            effects.finish().as_slice(),
            [Effect::Schedule { after, .. }] if *after == POLL * 2
        ));
    }

    #[test]
    fn scheduled_maintenance_is_shown_only_before_its_end_and_within_a_day() {
        let now = Timestamp::from_unix_millis(0).expect("timestamp");
        let scheduled = |starts, ends| StatusEvent {
            kind: StatusEventKind::Maintenance,
            phase: StatusEventPhase::Scheduled,
            impact: StatusImpact::Minor,
            name: "Maintenance".to_owned(),
            starts: Some(Timestamp::from_unix_millis(starts).expect("start")),
            ends: Some(Timestamp::from_unix_millis(ends).expect("end")),
            url: None,
        };
        let before_day = scheduled(86_399_999, 100_000_000);
        let after_day = scheduled(86_400_001, 100_000_000);
        let ended = scheduled(-2, -1);
        assert!(is_shown(&before_day, now));
        assert!(!is_shown(&after_day, now));
        assert!(!is_shown(&ended, now));
    }
}
