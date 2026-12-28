//! The instance's status page (upstream #4965): where discovery says it is, and its summaries.
//! Every document here is made up.

use fluxer_proto::WellKnown;
use fluxer_proto::models::{
    StatusEvent, StatusEventKind, StatusEventPhase, StatusImpact, StatusPage, StatusPageFormat,
};
use serde_json::{Value, json};

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const FLUXER: &str = r#"{
  "status": { "indicator": "major", "description": "Partial outage" },
  "events": [
    {
      "type": "incident",
      "status": "investigating",
      "impact": "major",
      "name": "Messages are slow to send",
      "starts": "2026-12-28T10:00:00.000Z",
      "ends": null,
      "url": "https://status.example.org/incidents/1"
    },
    {
      "type": "maintenance",
      "status": "in_progress",
      "impact": "minor",
      "name": "Media storage move",
      "starts": "2026-12-28T09:00:00.000Z",
      "ends": "2026-12-28T13:00:00.000Z",
      "url": "https://status.example.org/maintenance/2"
    },
    {
      "type": "maintenance",
      "status": "scheduled",
      "impact": "none",
      "name": "Database upgrade",
      "starts": "2026-12-29T02:00:00.000Z",
      "ends": "2026-12-29T04:00:00.000Z",
      "url": "https://status.example.org/maintenance/3"
    },
    {
      "type": "incident",
      "status": "resolved",
      "impact": "critical",
      "name": "Sign-in was down",
      "starts": "2026-12-27T10:00:00.000Z",
      "ends": "2026-12-27T11:00:00.000Z",
      "url": "https://status.example.org/incidents/0"
    }
  ]
}"#;
const INSTATUS: &str = r#"{
  "page": { "name": "Example", "url": "https://status.example.org", "status": "HASISSUES" },
  "activeIncidents": [
    {
      "name": "Voice calls drop",
      "started": "2026-12-28T10:00:00.000Z",
      "status": "IDENTIFIED",
      "impact": "MAJOROUTAGE",
      "url": "https://status.example.org/incident/1"
    }
  ],
  "activeMaintenances": [
    {
      "name": "Database upgrade",
      "start": "2026-12-29T02:00:00.000Z",
      "status": "NOTSTARTEDYET",
      "duration": "120",
      "url": "https://status.example.org/maintenance/2"
    }
  ]
}"#;

fn page(branding: Value) -> Option<StatusPage> {
    let mut document: Value = serde_json::from_str(WELL_KNOWN).expect("the fixture");
    document["app_public"]["branding"] = branding;
    serde_json::from_value::<WellKnown>(document)
        .expect("a branding of any shape is read")
        .status_page()
}

fn fluxer(events: Value) -> Option<Vec<StatusEvent>> {
    let summary = json!({"status": {"indicator": "major"}, "events": events});
    StatusPageFormat::Fluxer.events(summary.to_string().as_bytes())
}

fn at(text: &str) -> Option<fluxer_proto::Timestamp> {
    Some(text.parse().expect("a time"))
}

#[test]
fn only_an_absent_format_falls_back_to_the_old_flag() {
    use StatusPageFormat::{Fluxer, Instatus};
    let format = |mut branding: Value| {
        branding["status_page_url"] = json!("https://status.example.org");
        page(branding).expect("a page").format
    };
    assert_eq!(format(json!({"status_page_format": "fluxer"})), Some(Fluxer));
    assert_eq!(
        format(json!({"status_page_format": "instatus"})),
        Some(Instatus)
    );
    assert_eq!(format(json!({"status_page_instatus": true})), Some(Instatus));
    assert_eq!(format(json!({"status_page_instatus": false})), None);
    assert_eq!(format(json!({"status_page_instatus": "true"})), None);
    assert_eq!(format(json!({})), None);
    for explicit in [json!(null), json!("statuspage"), json!("Fluxer"), json!(1)] {
        assert_eq!(
            format(json!({"status_page_format": explicit, "status_page_instatus": true})),
            None
        );
    }
    assert_eq!(
        format(json!({"status_page_format": "fluxer", "status_page_instatus": true})),
        Some(Fluxer)
    );
}

#[test]
fn a_page_needs_a_plain_web_address() {
    for refused in [
        json!(null),
        json!(""),
        json!(7),
        json!("status.example.org"),
        json!("/status"),
        json!("javascript:alert(1)"),
        json!("file:///etc/passwd"),
        json!("https://user@status.example.org"),
        json!("https://user:secret@status.example.org"),
    ] {
        assert_eq!(page(json!({"status_page_url": refused})), None, "{refused}");
    }
    assert_eq!(page(json!({})), None);
    assert_eq!(page(json!(null)), None);
    assert!(page(json!({"status_page_url": " http://status.example.org "})).is_some());
}

#[test]
fn the_summary_is_beside_the_page() {
    let summary = |url: &str, format: &str| {
        page(json!({"status_page_url": url, "status_page_format": format}))
            .and_then(|page| page.summary_url())
            .map(String::from)
    };
    assert_eq!(
        summary("https://status.example.org", "fluxer").as_deref(),
        Some("https://status.example.org/api/summary.json")
    );
    assert_eq!(
        summary("https://example.org:8443/status/?a=b#c", "instatus").as_deref(),
        Some("https://example.org:8443/status/summary.json")
    );
    assert_eq!(summary("https://status.example.org", "other"), None);
}

#[test]
fn a_fluxer_summary_lists_what_is_not_over() {
    let events = StatusPageFormat::Fluxer
        .events(FLUXER.as_bytes())
        .expect("a summary");
    let names: Vec<_> = events.iter().map(|event| event.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Messages are slow to send",
            "Media storage move",
            "Database upgrade"
        ]
    );
    assert_eq!(events[0].kind, StatusEventKind::Incident);
    assert_eq!(events[0].phase, StatusEventPhase::Ongoing);
    assert_eq!(events[0].impact, StatusImpact::Major);
    assert_eq!(events[0].starts, at("2026-12-28T10:00:00.000Z"));
    assert_eq!(events[0].ends, None);
    assert_eq!(
        events[0].url.as_ref().map(url::Url::as_str),
        Some("https://status.example.org/incidents/1")
    );
    assert_eq!(events[1].kind, StatusEventKind::Maintenance);
    assert_eq!(events[1].phase, StatusEventPhase::Ongoing);
    assert_eq!(events[2].phase, StatusEventPhase::Scheduled);
    assert_eq!(events[2].ends, at("2026-12-29T04:00:00.000Z"));
}

#[test]
fn an_instatus_summary_is_read_from_its_two_lists() {
    let events = StatusPageFormat::Instatus
        .events(INSTATUS.as_bytes())
        .expect("a summary");
    let [incident, maintenance] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(incident.kind, StatusEventKind::Incident);
    assert_eq!(incident.impact, StatusImpact::Critical);
    assert_eq!(maintenance.kind, StatusEventKind::Maintenance);
    assert_eq!(maintenance.phase, StatusEventPhase::Scheduled);
    assert_eq!(maintenance.ends, at("2026-12-29T04:00:00.000Z"));

    // A page without any leaves both lists out.
    let quiet = json!({"page": {"status": "UP"}}).to_string();
    assert_eq!(
        StatusPageFormat::Instatus.events(quiet.as_bytes()),
        Some(Vec::new())
    );
}

#[test]
fn a_bad_indicator_alone_is_no_incident() {
    assert_eq!(fluxer(json!([])), Some(Vec::new()));
}

#[test]
fn another_document_is_unreadable_not_empty() {
    for body in [
        "",
        "<html></html>",
        "null",
        "[]",
        "{}",
        r#"{"status": {"indicator": "none"}}"#,
        r#"{"events": []}"#,
        r#"{"status": "none", "events": []}"#,
        r#"{"status": {"indicator": null}, "events": []}"#,
        r#"{"status": {"indicator": "none"}, "events": {}}"#,
        INSTATUS,
    ] {
        let read = StatusPageFormat::Fluxer.events(body.as_bytes());
        assert_eq!(read, None, "{body}");
    }
    for body in [
        "{}",
        r#"{"page": {}}"#,
        r#"{"page": {"status": "UP"}, "activeIncidents": {}}"#,
        FLUXER,
    ] {
        let read = StatusPageFormat::Instatus.events(body.as_bytes());
        assert_eq!(read, None, "{body}");
    }
}

#[test]
fn an_unreadable_event_costs_only_itself() {
    let events = fluxer(json!([
        null,
        "incident",
        {"type": "incident", "status": "investigating"},
        {"type": "incident", "status": "investigating", "name": " \n "},
        {"type": "incident", "status": "a new word", "name": "Unknown status"},
        {"type": "incident", "name": "No status"},
        {"type": "outage", "status": "investigating", "name": "Unknown kind"},
        {
            "type": "incident",
            "status": "Investigating",
            "impact": 3,
            "name": "Two\n  lines\u{7}",
            "starts": "yesterday",
            "url": "javascript:alert(1)"
        }
    ]))
    .expect("a summary");
    let [event] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(event.name, "Two lines");
    assert_eq!(event.impact, StatusImpact::Unstated);
    assert_eq!(event.starts, None);
    assert_eq!(event.url, None);
}

#[test]
fn a_huge_summary_is_cut() {
    let event = json!({"type": "incident", "status": "active", "name": "é".repeat(5000)});
    let events = fluxer(Value::Array(vec![event; 500])).expect("a summary");
    assert_eq!(events.len(), 50);
    assert_eq!(events[0].name.chars().count(), 200);

    let summary = json!({
        "page": {"status": "UP"},
        "activeMaintenances": [{
            "name": "Long",
            "start": "2026-12-29T02:00:00.000Z",
            "status": "INPROGRESS",
            "duration": u64::MAX
        }]
    });
    let events = StatusPageFormat::Instatus
        .events(summary.to_string().as_bytes())
        .expect("a summary");
    assert_eq!(events[0].ends, None);
}
