//! The status page's strip: above the screen while the page announces something, and no room
//! taken otherwise, whatever the page's address and format. No screenshot.

use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, EffectId, UserAction,
};
use flaxative_ui::UiMessage;
use flaxative_ui::screens::status_notice;
use fluxer_proto::models::{StatusEvent, StatusPageFormat};
use fluxer_proto::{LoginResponse, Snowflake, WellKnown};
use iced::advanced::widget::operation::focusable;
use iced::widget::{Id, column, text, text_input};
use iced::{Point, mouse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod common;
use common::{CHARLIE, LOGIN_OK, READY, WELL_KNOWN, dispatch};

mod headless;
use headless::{Frame, Harness};

const PAGE: &str = "https://status.example.org/";
const INCIDENT: &str = "https://status.example.org/incidents/1";
const LABEL: &str = "Ongoing incident \u{00b7} Major \u{00b7} API trouble";
const SCREEN: &str = "the screen below";
const FIELD: &str = "field";

/// `login_ok.json` for the user of `ready.json`: the two fixtures name different users.
fn login_of_ready_user() -> LoginResponse {
    let mut answer: Value = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    answer["user_id"] = json!(CHARLIE.to_string());
    answer["user"]["id"] = json!(CHARLIE.to_string());
    serde_json::from_value(answer).expect("a login answer")
}

fn user_id(app: &App) -> Option<Snowflake> {
    app.session.user().map(|user| user.id)
}

/// Every read of the status page in `effects`.
fn status_reads(effects: &[Effect]) -> Vec<EffectId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchStatusPage { page },
            } => {
                assert_eq!(page.url.as_str(), PAGE);
                Some(*id)
            }
            _ => None,
        })
        .collect()
}

/// Signed in on an instance with `branding`, and the status reads the login's answer started.
fn signed_in(branding: Value) -> (App, Vec<EffectId>) {
    let mut document: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    document["app_public"]["branding"] = branding;
    let well_known: WellKnown = serde_json::from_value(document).expect("a discovery document");

    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    let mut before = app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    before.extend(app.apply(CoreEvent::Api(ApiResult::Discover(well_known))));
    assert!(status_reads(&before).is_empty(), "read before the sign-in");

    let effects = app.apply(CoreEvent::Api(ApiResult::Login(login_of_ready_user())));
    assert_eq!(user_id(&app), Some(Snowflake(CHARLIE)));
    let reads = status_reads(&effects);

    let effects = app.apply(CoreEvent::Gateway(dispatch(READY)));
    assert_eq!(user_id(&app), Some(Snowflake(CHARLIE)));
    assert!(status_reads(&effects).is_empty(), "read again on READY");
    (app, reads)
}

/// Signed in on an instance whose page can be read, and its first read, on its way.
fn reading() -> (App, EffectId) {
    let (app, reads) = signed_in(json!({
        "status_page_url": PAGE,
        "status_page_format": "fluxer",
    }));
    let [read] = reads[..] else {
        panic!("one read of the status page, not {reads:?}");
    };
    (app, read)
}

/// Answers the read `id` and lets the wait run out: the next read, now on its way.
fn answer(app: &mut App, id: EffectId, events: Option<Vec<StatusEvent>>) -> EffectId {
    let effects = app.apply(CoreEvent::Api(ApiResult::StatusPageRead { id, events }));
    let timer = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the wait before the next read");
    let reads = status_reads(&app.apply(CoreEvent::Timer(timer)));
    let [next] = reads[..] else {
        panic!("one read after the wait, not {reads:?}");
    };
    next
}

fn incident(url: Option<&str>) -> Vec<StatusEvent> {
    let summary = json!({
        "status": {"indicator": "major"},
        "events": [{
            "type": "incident",
            "status": "investigating",
            "impact": "major",
            "name": "API trouble",
            "url": url,
        }],
    });
    StatusPageFormat::Fluxer
        .events(summary.to_string().as_bytes())
        .expect("a summary")
}

fn view(app: &App) -> flaxative_ui::Element<'static, UiMessage> {
    let screen: flaxative_ui::Element<'static, UiMessage> =
        column![text(SCREEN), text_input("", "").id(FIELD)].into();
    status_notice::over(screen, app)
}

/// The height of the strip; the screen, always the second child, starts right below it.
fn strip_height(frame: &Frame<'_, UiMessage>) -> f32 {
    let [strip, screen] = frame.node().children() else {
        panic!("the strip and the screen are the two children");
    };
    let height = strip.bounds().height;
    assert!((screen.bounds().y - height).abs() < 0.01);
    height
}

/// What a click at the top of the window opens.
fn opened(harness: &mut Harness, app: &App) -> Option<String> {
    let mut frame = harness.frame(view(app));
    let clicked = harness.click(&mut frame, Point::new(450.0, 4.0), mouse::Button::Left);
    match &clicked[..] {
        [] => None,
        [UiMessage::Core(CoreEvent::User(UserAction::OpenUrl(url)))] => Some(url.to_string()),
        other => panic!("{other:?}"),
    }
}

fn assert_no_strip(app: &App, case: &str) {
    let mut harness = Harness::new();
    let mut frame = harness.frame(view(app));
    assert_eq!(harness.texts(&mut frame), [SCREEN], "{case}");
    assert!(strip_height(&frame) <= 0.0, "{case}");
    assert_eq!(opened(&mut harness, app), None, "{case}");
}

#[test]
fn a_page_with_nothing_to_announce_takes_no_room() {
    let (app, reads) = signed_in(json!({}));
    assert!(reads.is_empty());
    assert!(app.session.status_page.link().is_none());
    assert_no_strip(&app, "no page");

    for branding in [
        json!({"status_page_url": PAGE}),
        json!({"status_page_url": PAGE, "status_page_format": null}),
        json!({"status_page_url": PAGE, "status_page_format": "other"}),
    ] {
        let case = format!("link only: {branding}");
        let (app, reads) = signed_in(branding);
        assert!(reads.is_empty(), "{case}");
        assert!(app.session.status_page.link().is_some(), "{case}");
        assert_no_strip(&app, &case);
    }

    let (mut app, read) = reading();
    assert_no_strip(&app, "first read on its way");
    let next = answer(&mut app, read, Some(Vec::new()));
    assert_no_strip(&app, "healthy");
    answer(&mut app, next, None);
    assert_no_strip(&app, "failed");
}

#[test]
fn a_notice_links_to_its_event_and_clears_without_touching_the_screen() {
    let (mut app, mut read) = reading();
    let mut harness = Harness::new();
    let mut frame = harness.frame(view(&app));
    let _: Option<()> = harness.run(&mut frame, focusable::focus(Id::new(FIELD)));
    let focused = harness.run(&mut frame, focusable::find_focused());
    assert_eq!(focused, Some(Id::new(FIELD)));
    let mut tree = frame.into_tree();

    for (url, opens, cleared_by) in [
        (Some(INCIDENT), INCIDENT, Some(Vec::new())),
        (None, PAGE, None),
    ] {
        read = answer(&mut app, read, Some(incident(url)));
        let mut frame = harness.frame_after(view(&app), tree);
        assert_eq!(harness.texts(&mut frame), [LABEL, SCREEN]);
        assert!(strip_height(&frame) > 0.0);
        let focused = harness.run(&mut frame, focusable::find_focused());
        assert_eq!(focused, Some(Id::new(FIELD)));
        tree = frame.into_tree();
        assert_eq!(opened(&mut harness, &app).as_deref(), Some(opens));

        read = answer(&mut app, read, cleared_by);
        let mut frame = harness.frame_after(view(&app), tree);
        assert_eq!(harness.texts(&mut frame), [SCREEN]);
        assert!(strip_height(&frame) <= 0.0);
        let focused = harness.run(&mut frame, focusable::find_focused());
        assert_eq!(focused, Some(Id::new(FIELD)));
        tree = frame.into_tree();
        assert_eq!(opened(&mut harness, &app), None);
    }
}
