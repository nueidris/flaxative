//! Settings → Privacy (Settings plan Task 18; spec §9, rows 40, 41, 43–47, 50, 51): the
//! page's sections around Game activity, the question of a "Direct messages" switch, the
//! voice-activity confirmation and cooldown, the export's status line and download, and the
//! data-request wizard.
//!
//! The store is a real one (the rules are Settings 17's): what a message does is checked as
//! the `UserAction` it becomes and, applied, as the requests and the state it leaves; what is
//! drawn is read from a headless frame. Every value is a fixture's made-up one.

use flaxative_core::effect::ApiRequest;
use flaxative_core::settings::data_requests::{
    DataRequestAction, DateMode, Kind, RequestKind, Scope, Step,
};
use flaxative_core::settings::privacy::{
    CustomGroup, DmAnswer, DmSenders, FriendSource, Permission, PrivacyAction,
};
use flaxative_core::settings::{Private, SettingsAction};
use flaxative_core::{ApiResult, App, CoreEvent, Effect, SettingsTab, UserAction};
use flaxative_ui::screens::settings::{
    self, Message, Outcome, Panel, State, data_request, privacy,
};
use flaxative_ui::widgets::settings_shell::PAGE_ID;
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::models::data_requests::{Harvest, HarvestDownload};
use fluxer_proto::{GatewayEvent, ProfilePrivacy, Timestamp};
use iced::{Size, mouse};
use serde_json::json;

mod common;
mod headless;
use common::{app_with_history_in_zone, user};
use headless::Harness;

/// The clock of every test: 2026-11-22 12:00 UTC.
const NOW_MS: i64 = 1_795_348_800_000;
const HOUR_MS: i64 = 60 * 60 * 1000;
/// A made-up export link.
const LINK: &str = "https://example.org/EXAMPLE-EXPORT-LINK?signature=made-up";

fn at(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("in range")
}

/// Logged in after the fixture's `READY` (two communities) with the machine's settings
/// loaded (the write queue sends from then on), in UTC, the clock stopped, Settings →
/// Privacy open.
fn app() -> App {
    let mut app = app_with_history_in_zone(0, Vec::new());
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(at(NOW_MS)));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::PrivacySafety)),
    );
    app
}

/// What the shell did with one message: the actions it told the store, their effects.
#[derive(Default)]
struct Done {
    actions: Vec<UserAction>,
    effects: Vec<Effect>,
}

/// Runs `message` as the shell does: the screen's state, then the store, then the sync.
fn act(app: &mut App, state: &mut State, message: Message) -> Done {
    settings::apply_local(state, &message);
    let actions = match settings::update_with(state, message, app) {
        Outcome::Action(action) => vec![action],
        Outcome::Actions(actions) => actions,
        _ => Vec::new(),
    };
    let mut done = Done::default();
    for action in actions {
        done.actions.push(action.clone());
        done.effects.extend(app.apply(CoreEvent::User(action)));
    }
    let _ = settings::sync(state, app);
    done
}

fn p(message: privacy::Message) -> Message {
    Message::Privacy(message)
}

fn w(message: data_request::Message) -> Message {
    p(privacy::Message::Wizard(message))
}

fn requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

/// The settings writes among `effects`.
fn writes(effects: &[Effect]) -> Vec<UserSettingsPatch> {
    requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::WriteUserSettings { patch, .. } => Some((**patch).clone()),
            _ => None,
        })
        .collect()
}

/// The harness, tall enough for the whole page.
fn harness() -> Harness {
    Harness::sized(Size::new(1280.0, 3200.0))
}

/// The texts of the settings screen with `state`.
fn texts(app: &App, state: &State) -> Vec<String> {
    let mut harness = harness();
    let mut frame = harness.frame(settings::view_with(app, state));
    harness.texts(&mut frame)
}

/// Settings section labels can also be drawn by the sidebar; use only the page for row order.
fn page_texts(app: &App, state: &State) -> Vec<String> {
    let mut harness = harness();
    let mut frame = harness.frame(settings::view_with(app, state));
    let page = harness.containers(&mut frame, PAGE_ID)[0];
    harness
        .placed(&mut frame)
        .into_iter()
        .filter(|(_, bounds)| bounds.center().x >= page.x)
        .map(|(text, _)| text)
        .collect()
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

/// What a click on the (last) text `label` of the screen publishes.
fn click(app: &App, state: &State, label: &str) -> Vec<Message> {
    let mut harness = harness();
    let mut frame = harness.frame(settings::view_with(app, state));
    let bounds = harness
        .placed(&mut frame)
        .into_iter()
        .filter(|(text, _)| text == label)
        .map(|(_, bounds)| bounds)
        .next_back()
        .unwrap_or_else(|| panic!("no {label:?} on the screen"));
    harness.click(&mut frame, bounds.center(), mouse::Button::Left)
}

/// What a click on the radio over the description `description` publishes (a radio's
/// label is drawn by the radio, not by a text widget).
fn click_radio(app: &App, state: &State, description: &str) -> Vec<Message> {
    let mut harness = harness();
    let mut frame = harness.frame(settings::view_with(app, state));
    let bounds = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == description)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("no {description:?} on the screen"));
    let at = iced::Point::new(bounds.x + 4.0, bounds.y - 12.0);
    harness.click(&mut frame, at, mouse::Button::Left)
}

fn panels(app: &App) -> Vec<Panel> {
    settings::model(app).panels
}

/// The page's section of `kind`.
fn find(app: &App, pick: impl Fn(&privacy::PrivacyPanel) -> bool) -> privacy::PrivacyPanel {
    panels(app)
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Privacy(panel) if pick(&panel) => Some(*panel),
            _ => None,
        })
        .expect("the section is on the page")
}

fn communication(app: &App) -> privacy::PrivacyPanel {
    find(app, |panel| {
        matches!(panel, privacy::PrivacyPanel::Communication { .. })
    })
}

fn harvest(status: &str, progress: u8) -> Harvest {
    serde_json::from_value(json!({
        "harvest_id": "1554245914976059400",
        "status": status,
        "created_at": "2026-11-22T11:00:00.000Z",
        "progress_percent": progress,
        "expires_at": if status == "completed" { json!("2026-11-29T11:00:00.000Z") } else { json!(null) },
    }))
    .expect("harvest")
}

fn position(texts: &[String], wanted: &str) -> usize {
    texts
        .iter()
        .position(|text| text == wanted)
        .unwrap_or_else(|| panic!("no {wanted:?} in {texts:?}"))
}

/// "Friends & direct messages" is the skeleton's "connections" section, between "Profile
/// privacy" and "Communication" as in the original (`PrivacySafetySections.ts:334`, #1233),
/// and its panel draws exactly that section.
#[test]
fn friends_and_direct_messages_is_its_own_section() {
    let ids: Vec<&str> = SettingsTab::PrivacySafety
        .sections()
        .iter()
        .map(|section| section.id)
        .collect();
    assert_eq!(
        ids[..3],
        ["profile-privacy", "connections", "communication"],
        "{ids:?}"
    );
    let connections = SettingsTab::PrivacySafety.sections()[1];
    assert_eq!(connections.label, privacy::FRIENDS_AND_DIRECT_MESSAGES);
    assert_eq!(connections.owner, 7);

    let app = app();
    let Some(profile) = privacy::model(&app, "profile-privacy") else {
        panic!("Profile privacy is drawn");
    };
    assert!(matches!(profile, privacy::PrivacyPanel::Profile { .. }));
    let Some(privacy::PrivacyPanel::Connections { friends, .. }) =
        privacy::model(&app, "connections")
    else {
        panic!("Friends & direct messages is drawn");
    };
    assert_eq!(
        friends,
        flaxative_core::selectors::settings_pages::friend_requests(&app)
    );
}

#[test]
fn sections_in_the_originals_order_with_game_activity_in_place() {
    let app = app();
    let kinds: Vec<&str> = panels(&app)
        .iter()
        .map(|panel| match panel {
            Panel::Privacy(panel) => match **panel {
                privacy::PrivacyPanel::Profile { .. } => "profile",
                privacy::PrivacyPanel::Connections { .. } => "connections",
                privacy::PrivacyPanel::Communication { .. } => "communication",
                privacy::PrivacyPanel::Activity { .. } => "activity",
                privacy::PrivacyPanel::Export { .. } => "export",
                privacy::PrivacyPanel::Deletion => "deletion",
            },
            Panel::GameActivity(_) => "game-activity",
            Panel::Placeholder { .. } => "placeholder",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "profile",
            "connections",
            "communication",
            "activity",
            "game-activity",
            "export",
            "deletion"
        ]
    );
    // The section titles as drawn, top to bottom (`PrivacySafetyTabInline.tsx`).
    let shown = page_texts(&app, &State::default());
    let order: Vec<usize> = [
        privacy::PROFILE_PRIVACY,
        privacy::FRIENDS_AND_DIRECT_MESSAGES,
        privacy::COMMUNICATION,
        privacy::ACTIVITY_SHARING,
        "Game activity",
        privacy::DATA_EXPORT,
        privacy::DATA_DELETION,
    ]
    .into_iter()
    .map(|title| position(&shown, title))
    .collect();
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{shown:?}");
    for row in [
        privacy::WHO_CAN_SEE_YOUR_PROFILE,
        privacy::FRIEND_REQUESTS,
        privacy::DIRECT_MESSAGES,
        privacy::INCOMING_CALLS,
        privacy::ALLOWED_CALLERS,
        privacy::GROUP_CHATS,
        privacy::ALLOWED_INVITES,
        privacy::SHARE_VOICE_ACTIVITY,
        privacy::EXPORT_MY_DATA,
        privacy::DELETE_MY_MESSAGES,
    ] {
        assert!(has(&shown, row), "{row:?} in {shown:?}");
    }
}

#[test]
fn each_control_emits_its_change() {
    let app = app();
    let privacy_action =
        |action: PrivacyAction| UserAction::Settings(SettingsAction::Privacy(action));
    let data_action =
        |action: DataRequestAction| UserAction::Settings(SettingsAction::DataRequest(action));
    let cases = [
        (
            privacy::Message::FriendSource(FriendSource::FriendsOfFriends, false),
            privacy_action(PrivacyAction::SetFriendSource {
                source: FriendSource::FriendsOfFriends,
                on: false,
            }),
        ),
        (
            privacy::Message::Callers(Permission::Everyone),
            privacy_action(PrivacyAction::SetCallers(Permission::Everyone)),
        ),
        (
            privacy::Message::CallCustom(CustomGroup::CommunityMembers, true),
            privacy_action(PrivacyAction::SetCallCustom {
                group: CustomGroup::CommunityMembers,
                on: true,
            }),
        ),
        (
            privacy::Message::CallsSilent(true),
            privacy_action(PrivacyAction::SetCallsSilent(true)),
        ),
        (
            privacy::Message::GroupInvites(Permission::Nobody),
            privacy_action(PrivacyAction::SetGroupInvites(Permission::Nobody)),
        ),
        (
            privacy::Message::GroupCustom(CustomGroup::FriendsOfFriends, true),
            privacy_action(PrivacyAction::SetGroupCustom {
                group: CustomGroup::FriendsOfFriends,
                on: true,
            }),
        ),
        (
            privacy::Message::DirectMessages(DmSenders::Bots, false),
            privacy_action(PrivacyAction::SetDirectMessages {
                senders: DmSenders::Bots,
                allow: false,
            }),
        ),
        (
            privacy::Message::AnswerDm(DmAnswer::Skip),
            privacy_action(PrivacyAction::AnswerDmQuestion(DmAnswer::Skip)),
        ),
        (
            privacy::Message::CloseDm,
            privacy_action(PrivacyAction::CloseDmQuestion),
        ),
        (
            privacy::Message::VoiceActivity(false),
            privacy_action(PrivacyAction::AskVoiceActivity(false)),
        ),
        // "Now" is the store's clock.
        (
            privacy::Message::ConfirmVoiceActivity,
            privacy_action(PrivacyAction::ConfirmVoiceActivity { now: at(NOW_MS) }),
        ),
        (
            privacy::Message::CloseVoiceActivity,
            privacy_action(PrivacyAction::CloseVoiceActivity),
        ),
        (
            privacy::Message::ExportMyData,
            data_action(DataRequestAction::OpenWizard(RequestKind::Export)),
        ),
        (
            privacy::Message::DownloadExport,
            data_action(DataRequestAction::DownloadExport),
        ),
        (
            privacy::Message::DeleteMyMessages,
            data_action(DataRequestAction::OpenWizard(RequestKind::Delete)),
        ),
    ];
    for (message, wanted) in cases {
        let outcome = settings::update_with(&mut State::default(), p(message.clone()), &app);
        let Outcome::Action(action) = outcome else {
            panic!("{message:?} told the store nothing");
        };
        // `UserAction` has no `PartialEq`: compared as written (no value here is hidden).
        assert_eq!(format!("{action:?}"), format!("{wanted:?}"), "{message:?}");
    }
    // "Who can see your full profile" writes the account's member through the queue; the
    // choice shown writes nothing.
    let outcome = settings::update_with(
        &mut State::default(),
        p(privacy::Message::ProfilePrivacy(
            ProfilePrivacy::FriendsOnly,
        )),
        &app,
    );
    let Outcome::Action(UserAction::Settings(SettingsAction::Write(patch))) = outcome else {
        panic!("not a write: {outcome:?}");
    };
    assert_eq!(patch.profile_privacy, Some(ProfilePrivacy::FriendsOnly));
    let shown = match find(&app, |panel| {
        matches!(panel, privacy::PrivacyPanel::Profile { .. })
    }) {
        privacy::PrivacyPanel::Profile {
            profile_privacy, ..
        } => profile_privacy,
        _ => unreachable!(),
    };
    assert!(matches!(
        settings::update_with(
            &mut State::default(),
            p(privacy::Message::ProfilePrivacy(shown)),
            &app
        ),
        Outcome::None
    ));

    // The drawn controls send them: a radio, a switch, the export and delete buttons.
    let state = State::default();
    assert_eq!(
        click_radio(&app, &state, privacy::FRIENDS_ONLY_DESCRIPTION),
        [p(privacy::Message::ProfilePrivacy(
            ProfilePrivacy::FriendsOnly
        ))]
    );
    assert_eq!(
        click(&app, &state, privacy::EXPORT_MY_DATA),
        [p(privacy::Message::ExportMyData)]
    );
    assert_eq!(
        click(&app, &state, privacy::DELETE_MY_MESSAGES),
        [p(privacy::Message::DeleteMyMessages)]
    );
}

#[test]
fn custom_switches_only_for_the_custom_choice() {
    let mut app = app();
    let mut state = State::default();
    // Friends only (picked, or the fixture's already): no custom switch, the silent switch
    // shown.
    act(
        &mut app,
        &mut state,
        p(privacy::Message::Callers(Permission::FriendsOnly)),
    );
    let privacy::PrivacyPanel::Communication { calls, .. } = communication(&app) else {
        unreachable!()
    };
    assert_eq!(
        calls.choice,
        Permission::FriendsOnly,
        "a write is shown at once"
    );
    assert!(!calls.custom_switches);
    let shown = page_texts(&app, &state);
    let calls_at = position(&shown, privacy::INCOMING_CALLS);
    let groups_at = position(&shown, privacy::GROUP_CHATS);
    let section = &shown[calls_at..groups_at];
    assert!(!section.iter().any(|t| t == privacy::FRIENDS_OF_FRIENDS));
    assert!(section.iter().any(|t| t == privacy::CALLS_SILENTLY));

    // "Receive calls silently" on, then custom: the two switches appear, and the new choice
    // turned the silent call off, as the original's handler does.
    act(&mut app, &mut state, p(privacy::Message::CallsSilent(true)));
    let privacy::PrivacyPanel::Communication { calls, .. } = communication(&app) else {
        unreachable!()
    };
    assert!(calls.silent);
    act(
        &mut app,
        &mut state,
        p(privacy::Message::Callers(Permission::Custom)),
    );
    let privacy::PrivacyPanel::Communication { calls, .. } = communication(&app) else {
        unreachable!()
    };
    assert_eq!(calls.choice, Permission::Custom);
    assert!(calls.custom_switches);
    assert!(!calls.silent, "a new choice turns the silent call off");
    let shown = page_texts(&app, &state);
    let calls_at = position(&shown, privacy::INCOMING_CALLS);
    let groups_at = position(&shown, privacy::GROUP_CHATS);
    let section = &shown[calls_at..groups_at];
    assert!(section.iter().any(|t| t == privacy::FRIENDS_OF_FRIENDS));
    assert!(section.iter().any(|t| t == privacy::COMMUNITY_MEMBERS));

    // Nobody: no custom switch, no silent switch.
    act(
        &mut app,
        &mut state,
        p(privacy::Message::Callers(Permission::Nobody)),
    );
    let shown = page_texts(&app, &state);
    let calls_at = position(&shown, privacy::INCOMING_CALLS);
    let groups_at = position(&shown, privacy::GROUP_CHATS);
    let section = &shown[calls_at..groups_at];
    assert!(!section.iter().any(|t| t == privacy::FRIENDS_OF_FRIENDS));
    assert!(!section.iter().any(|t| t == privacy::CALLS_SILENTLY));

    // The group chats' custom choice has the two switches and no silent one.
    act(
        &mut app,
        &mut state,
        p(privacy::Message::GroupInvites(Permission::Custom)),
    );
    let shown = page_texts(&app, &state);
    let groups_at = position(&shown, privacy::GROUP_CHATS);
    let after = &shown[groups_at..position(&shown, privacy::ACTIVITY_SHARING)];
    assert!(after.iter().any(|t| t == privacy::FRIENDS_OF_FRIENDS));
    assert!(after.iter().any(|t| t == privacy::COMMUNITY_MEMBERS));
    assert!(!after.iter().any(|t| t == privacy::CALLS_SILENTLY));

    // "Everyone" on friend requests: the other two read on and do not answer.
    act(
        &mut app,
        &mut state,
        p(privacy::Message::FriendSource(FriendSource::Everyone, true)),
    );
    let privacy::PrivacyPanel::Connections { friends, .. } = find(&app, |panel| {
        matches!(panel, privacy::PrivacyPanel::Connections { .. })
    }) else {
        unreachable!()
    };
    assert!(friends.everyone && friends.friends_of_friends && friends.community_members);
    assert!(friends.others_disabled);
    assert!(
        click(&app, &state, privacy::FRIENDS_OF_FRIENDS_DESCRIPTION).is_empty(),
        "a disabled row"
    );
}

#[test]
fn apply_to_all_modal_has_the_three_answers() {
    let mut app = app();
    let mut state = State::default();
    // Turning the members' switch off in two communities asks first, and sends nothing.
    let done = act(
        &mut app,
        &mut state,
        p(privacy::Message::DirectMessages(DmSenders::Members, false)),
    );
    assert!(writes(&done.effects).is_empty());
    let shown = texts(&app, &state);
    for text in [
        privacy::BLOCK_MEMBERS_TITLE,
        privacy::BLOCK_MEMBERS_QUESTION,
        privacy::PER_COMMUNITY_NOTE,
        privacy::SKIP_THIS_STEP,
        privacy::BLOCK_FOR_ALL,
    ] {
        assert!(has(&shown, text), "{text:?} in {shown:?}");
    }
    assert_eq!(
        click(&app, &state, privacy::BLOCK_FOR_ALL),
        [p(privacy::Message::AnswerDm(DmAnswer::ApplyToAll))]
    );
    assert_eq!(
        click(&app, &state, privacy::SKIP_THIS_STEP),
        [p(privacy::Message::AnswerDm(DmAnswer::Skip))]
    );
    // "Block for all communities": the default with every community.
    let done = act(
        &mut app,
        &mut state,
        p(privacy::Message::AnswerDm(DmAnswer::ApplyToAll)),
    );
    let sent = writes(&done.effects);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].default_guilds_restricted, Some(true));
    assert_eq!(sent[0].restricted_guilds.as_ref().map(Vec::len), Some(2));
    assert!(
        !has(&texts(&app, &state), privacy::SKIP_THIS_STEP),
        "closed"
    );

    // The bots' switch asks with its own words; "Skip this step" sends the default alone
    // (a fresh store: the queue holds a second write until the first is answered).
    let mut app = self::app();
    let mut state = State::default();
    act(
        &mut app,
        &mut state,
        p(privacy::Message::DirectMessages(DmSenders::Bots, true)),
    );
    let shown = texts(&app, &state);
    assert!(has(&shown, privacy::ALLOW_BOTS_TITLE));
    assert!(has(&shown, privacy::ALLOW_BOTS_QUESTION));
    assert!(has(&shown, privacy::ALLOW_FOR_ALL));
    let done = act(
        &mut app,
        &mut state,
        p(privacy::Message::AnswerDm(DmAnswer::Skip)),
    );
    let sent = writes(&done.effects);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].bot_default_guilds_restricted, Some(false));
    assert_eq!(sent[0].bot_restricted_guilds, None);

    // Closed without an answer: nothing changes.
    act(
        &mut app,
        &mut state,
        p(privacy::Message::DirectMessages(DmSenders::Bots, false)),
    );
    let done = act(&mut app, &mut state, p(privacy::Message::CloseDm));
    assert!(writes(&done.effects).is_empty());
    assert!(!has(&texts(&app, &state), privacy::BLOCK_BOTS_TITLE));
}

#[test]
fn voice_activity_switch_disabled_on_cooldown_with_the_time() {
    let mut app = app();
    let mut state = State::default();
    // The switch asks first, with the original's words for turning sharing off.
    act(
        &mut app,
        &mut state,
        p(privacy::Message::VoiceActivity(false)),
    );
    let shown = texts(&app, &state);
    for text in [
        privacy::STOP_TITLE,
        privacy::STOP_BODY,
        privacy::STOP_CONFIRM,
    ] {
        assert!(has(&shown, text), "{text:?} in {shown:?}");
    }
    let done = act(
        &mut app,
        &mut state,
        p(privacy::Message::ConfirmVoiceActivity),
    );
    assert!(matches!(
        requests(&done.effects)[..],
        [ApiRequest::SetVoiceActivitySharing {
            share_voice_activity: false
        }]
    ));
    // On its way: the switch is off.
    let privacy::PrivacyPanel::Activity { voice, .. } = activity(&app) else {
        unreachable!()
    };
    assert!(voice.disabled && voice.submitting);

    // A change an hour and a quarter ago: disabled, with the time left under it.
    let mut app = self::app();
    let mut me = app.session.user().expect("logged in").clone();
    me.last_voice_activity_sharing_change_at = Some(at(NOW_MS - HOUR_MS - 15 * 60 * 1000));
    app.apply(CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(me))));
    let privacy::PrivacyPanel::Activity { voice, time_left } = activity(&app) else {
        unreachable!()
    };
    assert!(voice.disabled);
    assert_eq!(
        time_left.as_deref(),
        Some("Available again in 22 hours and 45 minutes")
    );
    let state = State::default();
    let shown = texts(&app, &state);
    assert!(has(&shown, "Available again in 22 hours and 45 minutes"));
    assert!(
        click(&app, &state, privacy::SHARE_VOICE_ACTIVITY_DESCRIPTION).is_empty(),
        "the switch does not answer"
    );
    // The original's units.
    use flaxative_core::settings::privacy::Remaining;
    let left = |hours, minutes, seconds| Remaining {
        hours,
        minutes,
        seconds,
    };
    assert_eq!(
        privacy::available_again(left(1, 0, 0)),
        "Available again in 1 hour"
    );
    assert_eq!(
        privacy::available_again(left(0, 1, 30)),
        "Available again in 1 minute"
    );
    assert_eq!(
        privacy::available_again(left(0, 0, 42)),
        "Available again in 42 seconds"
    );
}

fn activity(app: &App) -> privacy::PrivacyPanel {
    find(app, |panel| {
        matches!(panel, privacy::PrivacyPanel::Activity { .. })
    })
}

fn export(app: &App) -> privacy::PrivacyPanel {
    find(app, |panel| {
        matches!(panel, privacy::PrivacyPanel::Export { .. })
    })
}

#[test]
fn export_button_disabled_while_pending() {
    let mut app = app();
    let state = State::default();
    app.apply(CoreEvent::Api(ApiResult::LatestHarvest(Some(Box::new(
        harvest("processing", 42),
    )))));
    let privacy::PrivacyPanel::Export {
        row,
        status,
        downloadable,
    } = export(&app)
    else {
        unreachable!()
    };
    assert!(!row.can_request);
    assert!(!downloadable);
    assert_eq!(
        status.as_deref(),
        Some("Your export from Today at 11:00 AM is being prepared (42%).")
    );
    let shown = texts(&app, &state);
    assert!(has(
        &shown,
        "Your export from Today at 11:00 AM is being prepared (42%)."
    ));
    assert!(!has(&shown, privacy::DOWNLOAD_EXPORT));
    assert!(
        click(&app, &state, privacy::EXPORT_MY_DATA).is_empty(),
        "the button is off while an export runs"
    );
    // Failed: the button is back, with the original's line.
    app.apply(CoreEvent::Api(ApiResult::LatestHarvest(Some(Box::new(
        harvest("failed", 0),
    )))));
    assert!(has(
        &texts(&app, &state),
        "Your export from Today at 11:00 AM failed. You can request a new one."
    ));
    assert_eq!(
        click(&app, &state, privacy::EXPORT_MY_DATA),
        [p(privacy::Message::ExportMyData)]
    );
}

#[test]
fn download_opens_the_browser_through_the_link_effect() {
    let mut app = app();
    let mut state = State::default();
    app.apply(CoreEvent::Api(ApiResult::LatestHarvest(Some(Box::new(
        harvest("completed", 100),
    )))));
    let shown = texts(&app, &state);
    assert!(has(
        &shown,
        "Your export from Today at 11:00 AM is ready. The download expires on 11/29/2026, 11:00 AM."
    ));
    assert_eq!(
        click(&app, &state, privacy::DOWNLOAD_EXPORT),
        [p(privacy::Message::DownloadExport)]
    );
    let done = act(&mut app, &mut state, p(privacy::Message::DownloadExport));
    let [ApiRequest::FetchHarvestDownload { harvest_id }] = requests(&done.effects)[..] else {
        panic!("not the download: {:?}", done.effects);
    };
    let harvest_id = *harvest_id;
    let download: HarvestDownload = serde_json::from_value(json!({
        "download_url": LINK,
        "expires_at": "2026-11-29T11:00:00.000Z",
    }))
    .expect("download");
    let effects = app.apply(CoreEvent::Api(ApiResult::HarvestDownload {
        harvest_id,
        download,
    }));
    let opened: Vec<&url::Url> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::OpenUrl(url) => Some(url),
            _ => None,
        })
        .collect();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].as_str(), LINK);
    // The link is in no view state and in nothing the page shows.
    let _ = settings::sync(&mut state, &app);
    let model = format!("{:?} {:?}", settings::model(&app), state);
    assert!(!model.contains("EXAMPLE-EXPORT-LINK"), "{model}");
    assert!(
        !texts(&app, &state)
            .iter()
            .any(|text| text.contains("EXAMPLE-EXPORT-LINK"))
    );
}

/// Opens the wizard of `kind` from its button.
fn open_wizard(app: &mut App, state: &mut State, kind: RequestKind) {
    let message = match kind {
        RequestKind::Export => privacy::Message::ExportMyData,
        RequestKind::Delete => privacy::Message::DeleteMyMessages,
    };
    act(app, state, p(message));
}

fn step(app: &App) -> Step {
    flaxative_core::selectors::settings_pages::data_request_wizard(app)
        .expect("the wizard is open")
        .step
}

#[test]
fn wizard_next_disabled_until_valid() {
    let mut app = app();
    let mut state = State::default();
    open_wizard(&mut app, &mut state, RequestKind::Export);
    let shown = texts(&app, &state);
    for text in [
        data_request::EXPORT_TITLE,
        data_request::WHAT_TO_INCLUDE,
        data_request::EVERYTHING_DESCRIPTION,
        data_request::CUSTOM_SELECTION_DESCRIPTION,
        data_request::CANCEL,
        data_request::CONTINUE,
    ] {
        assert!(has(&shown, text), "{text:?} in {shown:?}");
    }
    // A custom export: "Which conversations" with its four switches.
    assert_eq!(
        click_radio(&app, &state, data_request::CUSTOM_SELECTION_DESCRIPTION),
        [w(data_request::Message::Scope(Scope::Custom))]
    );
    act(
        &mut app,
        &mut state,
        w(data_request::Message::Scope(Scope::Custom)),
    );
    assert_eq!(
        click(&app, &state, data_request::CONTINUE),
        [w(data_request::Message::Next)]
    );
    act(&mut app, &mut state, w(data_request::Message::Next));
    assert_eq!(step(&app), Step::Kinds);
    let shown = texts(&app, &state);
    assert!(has(&shown, data_request::GO_BACK));
    for kind in Kind::ALL {
        act(
            &mut app,
            &mut state,
            w(data_request::Message::Kind(kind, false)),
        );
    }
    // Nothing included: the original's sentence, and "Continue" does not answer.
    let shown = texts(&app, &state);
    assert!(has(&shown, data_request::NEED_INCLUSION), "{shown:?}");
    assert!(click(&app, &state, data_request::CONTINUE).is_empty());
    act(&mut app, &mut state, w(data_request::Message::Next));
    assert_eq!(step(&app), Step::Kinds);
    act(
        &mut app,
        &mut state,
        w(data_request::Message::Kind(Kind::GroupDms, true)),
    );
    assert!(!has(&texts(&app, &state), data_request::NEED_INCLUSION));
    // Communities off: the communities step is skipped, "Time range" is next.
    act(&mut app, &mut state, w(data_request::Message::Next));
    assert_eq!(step(&app), Step::When);
    act(
        &mut app,
        &mut state,
        w(data_request::Message::DateMode(DateMode::Custom)),
    );
    // A field that does not read: said under it, "Continue" off.
    act(
        &mut app,
        &mut state,
        w(data_request::Message::Start("not a date".to_owned())),
    );
    let shown = texts(&app, &state);
    assert!(
        has(&shown, "Enter a date as YYYY-MM-DD HH:MM."),
        "{shown:?}"
    );
    assert!(click(&app, &state, data_request::CONTINUE).is_empty());
    act(&mut app, &mut state, w(data_request::Message::Next));
    assert_eq!(step(&app), Step::When);
    // Start after end: the original's error, "Continue" off.
    act(
        &mut app,
        &mut state,
        w(data_request::Message::Start("2026-11-20".to_owned())),
    );
    act(
        &mut app,
        &mut state,
        w(data_request::Message::End("2026-11-01".to_owned())),
    );
    let shown = texts(&app, &state);
    assert!(has(&shown, data_request::DATE_RANGE_ERROR), "{shown:?}");
    assert!(click(&app, &state, data_request::CONTINUE).is_empty());
    // In order: on to the confirm step, which sums the filter up.
    act(
        &mut app,
        &mut state,
        w(data_request::Message::End("2026-11-21 08:30".to_owned())),
    );
    assert!(!has(&texts(&app, &state), data_request::DATE_RANGE_ERROR));
    act(&mut app, &mut state, w(data_request::Message::Next));
    assert_eq!(step(&app), Step::Confirm);
    let shown = texts(&app, &state);
    for text in [
        data_request::REVIEW_AND_CONFIRM,
        data_request::EXPORT_CONFIRM_CUSTOM,
        data_request::CUSTOM_SELECTION,
        data_request::GROUP_DMS,
        "Nov 20, 2026 to Nov 21, 2026",
        data_request::REQUEST_EXPORT,
    ] {
        assert!(has(&shown, text), "{text:?} in {shown:?}");
    }
    assert!(!has(&shown, data_request::DELETE_DANGER_NOTICE));
    // "Go back" returns to the dates as typed; "Cancel" on the first step closes.
    act(&mut app, &mut state, w(data_request::Message::Back));
    assert_eq!(step(&app), Step::When);
    assert_eq!(
        flaxative_core::selectors::settings_pages::data_request_wizard(&app)
            .and_then(|wizard| wizard.end),
        Some(at(NOW_MS - 27 * HOUR_MS - 30 * 60 * 1000)),
        "2026-11-21 08:30 UTC"
    );
    assert!(!state.privacy.is_empty());
    for _ in 0..2 {
        act(&mut app, &mut state, w(data_request::Message::Back));
    }
    assert_eq!(step(&app), Step::Scope);
    assert_eq!(
        click(&app, &state, data_request::CANCEL),
        [w(data_request::Message::Close)]
    );
    act(&mut app, &mut state, w(data_request::Message::Close));
    assert!(flaxative_core::selectors::settings_pages::data_request_wizard(&app).is_none());
    assert!(
        state.privacy.is_empty(),
        "the typed dates go with the wizard"
    );
}

#[test]
fn delete_confirm_is_the_danger_copy() {
    let mut app = app();
    let mut state = State::default();
    open_wizard(&mut app, &mut state, RequestKind::Delete);
    let shown = texts(&app, &state);
    for text in [
        data_request::DELETE_TITLE,
        data_request::CHOOSE_WHAT_DESCRIPTION,
        data_request::INACCESSIBLE_ONLY_DESCRIPTION,
    ] {
        assert!(has(&shown, text), "{text:?} in {shown:?}");
    }
    // Every step and every change before the confirmation sends nothing.
    let mut sent = Vec::new();
    for (message, at_step) in [
        (data_request::Message::Next, Step::Kinds),
        (data_request::Message::Next, Step::Communities),
    ] {
        sent.extend(act(&mut app, &mut state, w(message)).effects);
        assert_eq!(step(&app), at_step);
    }
    let shown = texts(&app, &state);
    assert!(has(&shown, data_request::COMMUNITY_FILTER));
    let guilds = flaxative_core::selectors::settings_pages::data_request_guilds(&app);
    let (first, name) = guilds[0];
    let name = name.to_owned();
    assert!(has(&shown, &name));
    sent.extend(
        act(
            &mut app,
            &mut state,
            w(data_request::Message::Guild(Private(first), true)),
        )
        .effects,
    );
    sent.extend(act(&mut app, &mut state, w(data_request::Message::Next)).effects);
    assert_eq!(step(&app), Step::When);
    sent.extend(act(&mut app, &mut state, w(data_request::Message::Next)).effects);
    assert_eq!(step(&app), Step::Confirm);
    assert!(requests(&sent).is_empty(), "{sent:?}");

    let shown = texts(&app, &state);
    for text in [
        data_request::REVIEW_AND_CONFIRM,
        data_request::DELETE_CONFIRM,
        data_request::DELETE_DANGER_NOTICE,
        data_request::CHOOSE_WHAT,
        "Direct messages (open and closed), Group DMs, Communities",
        "All except 1 community",
        data_request::ALL_TIME,
        data_request::DELETE_MESSAGES,
    ] {
        assert!(has(&shown, text), "{text:?} in {shown:?}");
    }
    assert_eq!(
        click(&app, &state, data_request::DELETE_MESSAGES),
        [w(data_request::Message::Submit)]
    );
    // The confirmation is the only thing that sends, and through the identity check.
    let done = act(&mut app, &mut state, w(data_request::Message::Submit));
    let sent = requests(&done.effects);
    assert!(
        matches!(
            sent[..],
            [ApiRequest::BulkDeleteMyMessages { sudo: None, .. }]
        ),
        "{sent:?}"
    );
    // While it is on its way, "Go back" does not answer.
    assert!(click(&app, &state, data_request::GO_BACK).is_empty());
}

#[test]
fn sensitive_content_section_is_not_shown() {
    let app = app();
    assert!(
        !panels(&app)
            .iter()
            .any(|panel| matches!(panel, Panel::Placeholder { .. })),
        "{:?}",
        panels(&app)
    );
    let shown = texts(&app, &State::default());
    assert!(!has(&shown, "Sensitive content"));
    assert!(!shown.iter().any(|text| text == settings::placeholder::TEXT));
}

#[test]
fn the_wizards_debug_holds_no_date_or_community() {
    let mut app = app();
    let mut state = State::default();
    open_wizard(&mut app, &mut state, RequestKind::Delete);
    let guild = flaxative_core::selectors::settings_pages::data_request_guilds(&app)[0].0;
    let messages = [
        w(data_request::Message::Guild(Private(guild), true)),
        w(data_request::Message::Start("2026-11-20 07:45".to_owned())),
        w(data_request::Message::End("2026-11-21".to_owned())),
    ];
    for message in &messages {
        act(&mut app, &mut state, message.clone());
    }
    let debug = format!("{messages:?} {state:?}");
    for secret in ["2026-11-20", "2026-11-21", &guild.0.to_string()] {
        assert!(!debug.contains(secret), "{secret} in {debug}");
    }
}
