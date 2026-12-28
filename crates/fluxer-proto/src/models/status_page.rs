//! The instance's public status page (`app_public.branding.status_page_url`, upstream #4965) and
//! the two summaries it can be read from: Fluxer's own (`/api/summary.json`) and Instatus's
//! (`/summary.json`).
//!
//! The page is a third-party document. What cannot be read is `None`, an event that cannot be
//! read is left out, and nothing is made up from the overall indicator alone.

use serde_json::Value;
use url::Url;

use crate::Timestamp;

/// Events read from one summary; the rest are ignored.
const EVENTS_MAX: usize = 50;
/// Characters kept of an event's name.
const NAME_MAX: usize = 200;

/// Where the instance publishes its status, and how to read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusPage {
    /// An http(s) address with a host and no credentials.
    pub url: Url,
    /// `None`: the page can only be linked to.
    pub format: Option<StatusPageFormat>,
}

/// `app_public.branding.status_page_format`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusPageFormat {
    Fluxer,
    Instatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusEventKind {
    Incident,
    Maintenance,
}

/// Where an event stands. One that is over is not read at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusEventPhase {
    Ongoing,
    Scheduled,
}

/// How bad an event is, mildest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum StatusImpact {
    /// None, or a word this client does not know.
    #[default]
    Unstated,
    Minor,
    Major,
    Critical,
}

/// An incident or a maintenance the status page lists as ongoing or scheduled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusEvent {
    pub kind: StatusEventKind,
    pub phase: StatusEventPhase,
    pub impact: StatusImpact,
    /// One line, never empty.
    pub name: String,
    pub starts: Option<Timestamp>,
    pub ends: Option<Timestamp>,
    /// The event's own page, held to the same rules as [`StatusPage::url`].
    pub url: Option<Url>,
}

impl StatusPage {
    /// Reads `app_public.branding`. `None` without a usable `status_page_url`.
    ///
    /// Only an absent `status_page_format` falls back to the older `status_page_instatus`; an
    /// explicit `null` or an unknown format means the page can only be linked to.
    pub(super) fn from_branding(branding: &Value) -> Option<Self> {
        let url = web_url(branding.get("status_page_url")?)?;
        let format = match branding.get("status_page_format") {
            None => (branding.get("status_page_instatus") == Some(&Value::Bool(true)))
                .then_some(StatusPageFormat::Instatus),
            Some(format) => match format.as_str() {
                Some("fluxer") => Some(StatusPageFormat::Fluxer),
                Some("instatus") => Some(StatusPageFormat::Instatus),
                _ => None,
            },
        };
        Some(Self { url, format })
    }

    /// The address of the page's summary; `None` when the page can only be linked to.
    #[must_use]
    pub fn summary_url(&self) -> Option<Url> {
        let path = match self.format? {
            StatusPageFormat::Fluxer => "/api/summary.json",
            StatusPageFormat::Instatus => "/summary.json",
        };
        let mut url = self.url.clone();
        url.set_query(None);
        url.set_fragment(None);
        let path = format!("{}{path}", url.path().trim_end_matches('/'));
        url.set_path(&path);
        Some(url)
    }
}

impl StatusPageFormat {
    /// The ongoing and scheduled events of a summary. `None` when `body` is not a summary of
    /// this format, which is not the same as a summary without events.
    #[must_use]
    pub fn events(self, body: &[u8]) -> Option<Vec<StatusEvent>> {
        let summary: Value = serde_json::from_slice(body).ok()?;
        match self {
            Self::Fluxer => fluxer_events(&summary),
            Self::Instatus => instatus_events(&summary),
        }
    }
}

fn fluxer_events(summary: &Value) -> Option<Vec<StatusEvent>> {
    summary.get("status")?.get("indicator")?.as_str()?;
    let events = summary.get("events")?.as_array()?;
    let read = events.iter().take(EVENTS_MAX).filter_map(|event| {
        let kind = match first(event, &["type", "kind"])?.as_str()? {
            "incident" => StatusEventKind::Incident,
            "maintenance" => StatusEventKind::Maintenance,
            _ => return None,
        };
        let starts = timestamp(first(event, &["starts", "starts_at"]));
        let ends = timestamp(first(event, &["ends", "ends_at"]));
        read_event(event, kind, starts, ends)
    });
    Some(read.collect())
}

fn instatus_events(summary: &Value) -> Option<Vec<StatusEvent>> {
    summary.get("page")?.get("status")?.as_str()?;
    let list = |key: &str| match summary.get(key) {
        None | Some(Value::Null) => Some(&[] as &[Value]),
        Some(list) => list.as_array().map(Vec::as_slice),
    };
    let incidents = list("activeIncidents")?.iter().filter_map(|event| {
        let starts = timestamp(event.get("started"));
        read_event(event, StatusEventKind::Incident, starts, None)
    });
    let maintenances = list("activeMaintenances")?.iter().filter_map(|event| {
        let starts = timestamp(event.get("start"));
        let ends = starts.and_then(|starts| after_minutes(starts, event.get("duration")?));
        read_event(event, StatusEventKind::Maintenance, starts, ends)
    });
    Some(incidents.chain(maintenances).take(EVENTS_MAX).collect())
}

/// `None` for an event that is over, or whose status or name cannot be read.
fn read_event(
    event: &Value,
    kind: StatusEventKind,
    starts: Option<Timestamp>,
    ends: Option<Timestamp>,
) -> Option<StatusEvent> {
    let phase = match word(event.get("status")?.as_str()?).as_str() {
        "investigating" | "identified" | "monitoring" | "inprogress" | "verifying" | "active"
        | "ongoing" => StatusEventPhase::Ongoing,
        "scheduled" | "notstartedyet" | "upcoming" => StatusEventPhase::Scheduled,
        _ => return None,
    };
    let impact = event.get("impact").and_then(Value::as_str).map(word);
    let impact = match impact.as_deref() {
        Some("minor" | "minoroutage" | "degradedperformance") => StatusImpact::Minor,
        Some("major" | "partialoutage") => StatusImpact::Major,
        Some("critical" | "majoroutage") => StatusImpact::Critical,
        _ => StatusImpact::Unstated,
    };
    Some(StatusEvent {
        kind,
        phase,
        impact,
        name: one_line(event.get("name")?.as_str()?)?,
        starts,
        ends,
        url: event.get("url").and_then(web_url),
    })
}

fn first<'a>(event: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| event.get(key))
}

/// `In progress`, `in_progress` and `INPROGRESS` are the same word.
fn word(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn one_line(text: &str) -> Option<String> {
    let line = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!line.is_empty()).then(|| line.chars().take(NAME_MAX).collect())
}

fn timestamp(value: Option<&Value>) -> Option<Timestamp> {
    value?.as_str()?.parse().ok()
}

/// Instatus writes a duration as minutes, in a string.
fn after_minutes(starts: Timestamp, minutes: &Value) -> Option<Timestamp> {
    let minutes = match minutes {
        Value::String(text) => text.trim().parse::<u64>().ok()?,
        other => other.as_u64()?,
    };
    let millis = i64::try_from(minutes).ok()?.checked_mul(60_000)?;
    Timestamp::from_unix_millis(starts.unix_millis().checked_add(millis)?)
}

fn web_url(value: &Value) -> Option<Url> {
    let url = Url::parse(value.as_str()?.trim()).ok()?;
    let web = matches!(url.scheme(), "http" | "https") && url.has_host();
    (web && url.username().is_empty() && url.password().is_none()).then_some(url)
}
