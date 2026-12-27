//! Streaming privacy in the UI (Settings plan Task 22; spec §11, rows 18 and 24): the
//! Appearance section's six switches, the gate of the account pages, every mask that is drawn
//! (invite links in text, cards, the invite modal and the invite lists; notes and "Add note";
//! the window title and the tray) and the bar with "Turn off".
//!
//! The store is driven through `App::apply` with the fixtures; no test reads a process: a
//! capture program "runs" because the store is told `StreamerEvent::Detected(true)`, as the
//! detector's fake would tell it.

mod common;
mod headless;

use common::dailyuse::{DAILYUSE_READY, WEEKEND, answer_fetches, history_with};
use common::{DM_ADA, GENERAL, GRACE, GUILD, LOGIN_OK, WELL_KNOWN, dispatch, user};
use flaxative_core::admin::AdminAction;
use flaxative_core::admin::guild::GuildTab;
use flaxative_core::games::Reason;
use flaxative_core::persist::LocalSettings;
use flaxative_core::settings::streamer::{StreamerCommand, StreamerEvent};
use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey};
use flaxative_core::shell::{ShellEvent, TrayAvailability, TrayItem};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, InviteAction, PersistResult, ProfileTab,
    SettingsTab, UserAction,
};
use flaxative_ui::app::window_title;
use flaxative_ui::screens::entity_settings::{guild, invite_list};
use flaxative_ui::screens::main::{
    self, media, menus, modals::invite as invite_modal, streamer_bar,
};
use flaxative_ui::screens::settings::{self, Message, Panel, State, streamer};
use flaxative_ui::widgets::message_content::invite as invite_card;
use flaxative_ui::widgets::rich_text::{
    INVITE_LINK_MASKED, RenderCtx, TextDisplay, mask_invite_links, parse_message, spans,
};
use flaxative_ui::{Local, UiMessage};
use fluxer_proto::models::InviteMetadata;
use fluxer_proto::{Message as ProtoMessage, Snowflake, UserProfileResponse};
use headless::Harness;
use iced::{Event, Point, Size, mouse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const SERVERADMIN_READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
const SERVERADMIN_INVITES: &str = include_str!("../../../fixtures/serveradmin/invites.json");
const GRACE_PROFILE: &str = include_str!("../../../fixtures/dailyuse/profile_grace.json");
const INVITE_METADATA: &str = include_str!("../../../fixtures/rest/invite_metadata.json");
/// The build `window_title` names.
const DEV: &str = "dev 5817ae6c0d1e";

// --- The store --------------------------------------------------------------------------

/// A store whose settings were loaded (the `[streamer]` table at its defaults), then logged
/// in to `ready` on `instance`.
fn logged_in(instance: &str, ready: &str) -> App {
    let mut app = App::new(CoreConfig::new(Url::parse(instance).expect("instance URL")));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(uuid::Uuid::from_u128(7), "status-token".to_owned()),
        cached_ready: None,
    }));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let mut frame: Value = serde_json::from_str(ready).expect("READY");
    frame["t"] = json!("READY");
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    app
}

/// The `dailyuse` scenario with #general open on its invite links, every code answered (the
/// devserver's answers, as `tests/invites.rs`).
fn dailyuse() -> App {
    let mut app = logged_in("https://fluxer.forked.io/", DAILYUSE_READY);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut history: Vec<ProtoMessage> = history_with("/invite/");
    // A link with words around it: the text is drawn (a message of a link alone is its card).
    let mut lounge = history[0].clone();
    lounge.id = Snowflake(1_554_264_092_858_908_999);
    lounge.content = "Come over: https://fluxer.forked.io/invite/lounge".to_owned();
    history.push(lounge);
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: history.into_iter().rev().collect(),
    }));
    for action in invite_card::unresolved(&app) {
        let effects = app.apply(CoreEvent::User(action));
        answer_fetches(&mut app, &effects);
    }
    app
}

/// One `[streamer]` switch, as the page writes it; the effects it had.
fn switch(app: &mut App, key: StreamerKey, on: bool) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Local(LocalChange::Streamer(key, on)),
    )))
}

/// Streaming privacy turned on by hand.
fn streaming(app: &mut App, on: bool) {
    switch(app, StreamerKey::Enabled, on);
}

fn watches(effects: &[Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Streamer(StreamerCommand::Watch(on)) => Some(*on),
            _ => None,
        })
        .collect()
}

// --- What is drawn ----------------------------------------------------------------------

fn settings_texts(app: &App) -> Vec<String> {
    let mut harness = Harness::sized(Size::new(1280.0, 3200.0));
    let mut frame = harness.frame(settings::view_with(app, &State::default()));
    harness.texts(&mut frame)
}

fn window_texts(app: &App, local: &Local) -> Vec<String> {
    let mut harness = Harness::sized(Size::new(1280.0, 800.0));
    let mut frame = harness.frame(flaxative_ui::view(app, local));
    harness.texts(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

fn mentions(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text.contains(wanted))
}

/// What a click at the right end of the settings row whose label is `label` publishes: the
/// switch is at the content column's right edge (x 1136 at 1280 px), centred on the row
/// (its label and, below it, `description`).
fn click_switch(app: &App, label: &str, description: Option<&str>) -> Vec<Message> {
    let mut harness = Harness::sized(Size::new(1280.0, 3200.0));
    let mut frame = harness.frame(settings::view_with(app, &State::default()));
    let placed = harness.placed(&mut frame);
    let find = |wanted: &str| {
        placed
            .iter()
            .find(|(text, _)| text == wanted)
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| panic!("no {wanted:?} on the page"))
    };
    let top = find(label);
    let bottom = description.map_or(top, find);
    let y = f32::midpoint(top.y, bottom.y + bottom.height);
    harness.click(&mut frame, Point::new(1126.0, y), mouse::Button::Left)
}

/// What a click on the (last) text `label` of the window publishes.
fn click_window(app: &App, local: &Local, label: &str) -> Vec<UiMessage> {
    let mut harness = Harness::sized(Size::new(1280.0, 800.0));
    let mut frame = harness.frame(flaxative_ui::view(app, local));
    let bounds = harness
        .placed(&mut frame)
        .into_iter()
        .filter(|(text, _)| text == label)
        .map(|(_, bounds)| bounds)
        .next_back()
        .unwrap_or_else(|| panic!("no {label:?} in the window"));
    harness.click(&mut frame, bounds.center(), mouse::Button::Left)
}

/// The store's actions for the window's messages, as the shell routes the main screen's.
fn main_actions(app: &App, local: &mut Local, messages: Vec<UiMessage>) -> Vec<UserAction> {
    messages
        .into_iter()
        .flat_map(|message| match message {
            UiMessage::Main(message) => main::update(local, message, app),
            _ => Vec::new(),
        })
        .collect()
}

fn debug(actions: &[UserAction]) -> String {
    format!("{actions:?}")
}

// --- The page ---------------------------------------------------------------------------

#[test]
fn six_switches_with_the_originals_strings() {
    let mut app = logged_in("https://fluxer.example/", DAILYUSE_READY);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let model = settings::model(&app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::StreamingPrivacy(model) => Some(model),
            _ => None,
        })
        .expect("Appearance has the section");
    // The defaults of spec §5.4: off, "auto" off, the four masks on.
    assert!(!model.switches.enabled && !model.switches.auto_enable);
    assert!(model.switches.hide_personal_information && model.switches.hide_invite_links);
    assert!(model.switches.disable_sounds && model.switches.disable_notifications);

    // `StreamerModeTab.tsx:11-42`, `UserMessageDescriptors.ts:149-152`.
    let texts = settings_texts(&app);
    for wanted in [
        "Streaming privacy",
        "Turn on streaming privacy",
        "Mask private details before sharing your screen or stream.",
        "Turn on automatically when OBS or XSplit is detected",
        "When streaming privacy is on",
        "Mask private account details like email, linked accounts, and notes",
        "Mask community invite links",
        "Mute app sound effects",
        "Pause notifications",
    ] {
        assert!(has(&texts, wanted), "{wanted:?}: {texts:?}");
    }

    // Each switch writes its key, once, as the store keeps it.
    let rows = [
        (
            streamer::ENABLE,
            Some(streamer::ENABLE_DESCRIPTION),
            StreamerKey::Enabled,
            true,
        ),
        (
            streamer::AUTO_ENABLE,
            Some(streamer::AUTO_ENABLE_DESCRIPTION),
            StreamerKey::AutoEnable,
            true,
        ),
        (
            streamer::HIDE_PERSONAL_INFORMATION,
            None,
            StreamerKey::HidePersonalInformation,
            false,
        ),
        (
            streamer::HIDE_INVITE_LINKS,
            None,
            StreamerKey::HideInviteLinks,
            false,
        ),
        (
            streamer::DISABLE_SOUNDS,
            None,
            StreamerKey::DisableSounds,
            false,
        ),
        (
            streamer::DISABLE_NOTIFICATIONS,
            None,
            StreamerKey::DisableNotifications,
            false,
        ),
    ];
    for (label, description, key, to) in rows {
        let messages = click_switch(&app, label, description);
        assert_eq!(
            messages,
            [Message::Streamer(streamer::Message::Set(key, to))],
            "{label}"
        );
        let outcome = settings::update(messages[0].clone(), &app);
        let settings::Outcome::Action(action) = outcome else {
            panic!("{label}: {outcome:?}");
        };
        assert_eq!(
            debug(&[action]),
            debug(&[UserAction::Settings(SettingsAction::Local(
                LocalChange::Streamer(key, to)
            ))]),
        );
    }
}

#[test]
fn auto_enable_row_explains_it_reads_running_programs() {
    let mut app = logged_in("https://fluxer.example/", DAILYUSE_READY);
    // Opening the page and drawing it start nothing: no watch, nothing detected.
    let effects = app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Appearance,
    ))));
    assert!(watches(&effects).is_empty(), "{effects:?}");
    let mut state = State::default();
    for action in settings::sync(&mut state, &app) {
        let effects = app.apply(CoreEvent::User(action));
        assert!(watches(&effects).is_empty(), "{effects:?}");
    }
    let texts = settings_texts(&app);
    assert!(has(&texts, streamer::AUTO_ENABLE_DESCRIPTION), "{texts:?}");
    assert!(
        streamer::AUTO_ENABLE_DESCRIPTION.contains("reads the names of the programs running"),
        "the sentence says plainly what is read"
    );
    assert!(!app.machine.streamer.detected);

    // Only the switch asks the store to watch; the store says why nothing can be seen.
    assert_eq!(
        watches(&switch(&mut app, StreamerKey::AutoEnable, true)),
        [true]
    );
    app.apply(CoreEvent::Streamer(StreamerEvent::Unavailable(
        Reason::Forbidden,
    )));
    let texts = settings_texts(&app);
    assert!(
        has(&texts, streamer::unavailable_sentence(Reason::Forbidden)),
        "{texts:?}"
    );
    // Off again: the watch ends and the sentence goes.
    assert_eq!(
        watches(&switch(&mut app, StreamerKey::AutoEnable, false)),
        [false]
    );
    let texts = settings_texts(&app);
    assert!(
        !has(&texts, streamer::unavailable_sentence(Reason::Forbidden)),
        "{texts:?}"
    );
}

/// Account, Devices, Authorized apps and Accounts (every account's username and instance,
/// #1393) are the gate while personal information is hidden.
#[test]
fn account_pages_and_accounts_are_the_gate_while_masked() {
    let gated = [
        SettingsTab::AccountSecurity,
        SettingsTab::Devices,
        SettingsTab::AuthorizedApps,
        SettingsTab::Accounts,
    ];
    let mut app = logged_in("https://fluxer.example/", DAILYUSE_READY);
    for tab in gated {
        user(&mut app, UserAction::OpenSettings(Some(tab)));
        assert!(
            !settings::model(&app).panels.contains(&Panel::StreamerGate),
            "{tab:?} before"
        );
    }

    // On by hand, and on because a capture program runs ("auto" with the fake's answer).
    let mut by_hand = app.clone();
    streaming(&mut by_hand, true);
    let mut detected = app.clone();
    switch(&mut detected, StreamerKey::AutoEnable, true);
    detected.apply(CoreEvent::Streamer(StreamerEvent::Detected(true)));
    for app in [&mut by_hand, &mut detected] {
        for tab in gated {
            user(app, UserAction::OpenSettings(Some(tab)));
            assert_eq!(
                settings::model(app).panels,
                [Panel::StreamerGate],
                "{tab:?}"
            );
            let texts = settings_texts(app);
            for wanted in [
                "Streaming privacy on",
                "Account and security details are hidden",
                "Turn off streaming privacy before viewing login or account security details.",
                "Open streaming privacy settings",
            ] {
                assert!(has(&texts, wanted), "{tab:?} {wanted:?}: {texts:?}");
            }
            for hidden in [
                "Sign-in details",
                "Security",
                "Current device",
                "Log out",
                "charlie",
                "fluxer.example",
            ] {
                assert!(!has(&texts, hidden), "{tab:?} {hidden:?}: {texts:?}");
            }
        }
        // The button opens Appearance, where the section is.
        let mut harness = Harness::sized(Size::new(1280.0, 3200.0));
        let mut frame = harness.frame(settings::view_with(app, &State::default()));
        let at = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == streamer::GATE_BUTTON)
            .map(|(_, bounds)| bounds.center())
            .expect("the button");
        let messages = harness.click(&mut frame, at, mouse::Button::Left);
        assert_eq!(
            messages,
            [Message::Streamer(streamer::Message::OpenSettings)]
        );
        assert_eq!(
            format!("{:?}", settings::update(messages[0].clone(), app)),
            format!(
                "{:?}",
                settings::Outcome::Action(UserAction::OpenSettings(Some(SettingsTab::Appearance)))
            )
        );
        // Other tabs are not the gate.
        user(app, UserAction::OpenSettings(Some(SettingsTab::Appearance)));
        assert!(!settings::model(app).panels.contains(&Panel::StreamerGate));
    }

    // "Mask private account details" off: the pages are themselves while streaming.
    switch(&mut by_hand, StreamerKey::HidePersonalInformation, false);
    for tab in gated {
        user(&mut by_hand, UserAction::OpenSettings(Some(tab)));
        assert!(
            !settings::model(&by_hand)
                .panels
                .contains(&Panel::StreamerGate)
        );
    }
}

// --- Invite links -----------------------------------------------------------------------

static NONE_REVEALED: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();

fn name(id: Snowflake) -> String {
    format!("name{}", id.0)
}

fn no_color(_: Snowflake) -> Option<iced::Color> {
    None
}

/// What the span builder needs, nothing resolved.
fn render_ctx() -> RenderCtx<'static> {
    RenderCtx {
        resolve_user: &name,
        resolve_channel: &name,
        resolve_role: &name,
        resolve_role_color: &no_color,
        revealed_spoilers: &NONE_REVEALED,
        utc_offset: time::UtcOffset::UTC,
        now_unix: 0,
        emoji: None,
        animate_emoji: false,
        display: TextDisplay::default(),
    }
}

/// #general's default invite created, the invite modal open.
fn with_invite_modal(app: &mut App) -> Local {
    user(
        app,
        UserAction::Invite(InviteAction::Create {
            channel_id: GENERAL,
        }),
    );
    app.apply(CoreEvent::Api(ApiResult::InviteCreated {
        channel_id: GENERAL,
        invite: Box::new(serde_json::from_str(INVITE_METADATA).expect("invite metadata")),
    }));
    Local::default()
}

/// Forked's Invites tab with `fixtures/serveradmin/invites.json`, as its owner, the store's
/// clock on 15 November (none of them expired).
fn invites_tab() -> App {
    let mut app = logged_in("https://fluxer.example/", SERVERADMIN_READY);
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Invites),
        }),
    );
    let invites: Vec<InviteMetadata> =
        serde_json::from_str(SERVERADMIN_INVITES).expect("invites fixture");
    app.apply(CoreEvent::Api(ApiResult::GuildInvites {
        guild_id: GUILD,
        invites,
    }));
    app
}

fn invites_frame_texts(app: &App) -> Vec<(String, iced::Rectangle)> {
    let model = guild::model(app).expect("community settings are open");
    let media = media::State::default();
    let state = guild::State::default();
    let mut harness = Harness::sized(Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, &state, &media));
    harness.placed(&mut frame)
}

/// What a click on the copy button of the row whose code is drawn as `code_text` publishes:
/// the pointer first moves over the row (the button is on its hover layer), then clicks just
/// after the code (`row![code, copy].spacing(8)`, the 24 px button).
fn click_row_copy(app: &App, code_text: &str) -> Vec<guild::Message> {
    let model = guild::model(app).expect("community settings are open");
    let media = media::State::default();
    let state = guild::State::default();
    let mut harness = Harness::sized(Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, &state, &media));
    let code = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == code_text)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("no {code_text:?} in {:?}", harness.texts(&mut frame)));
    let at = Point::new(code.x + code.width + 8.0 + 12.0, code.center_y());
    let mut published = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    let mut frame = harness.frame(guild::view(app, &model, &state, &media));
    published.extend(harness.click(&mut frame, at, mouse::Button::Left));
    published
}

#[test]
fn invite_code_is_masked_in_text_card_modal_and_lists() {
    // In chat: the link's text (the spans the message row draws) and its card.
    let mut app = dailyuse();
    let local = Local::default();
    let content = parse_message(
        "Come over: https://fluxer.forked.io/invite/lounge, or <https://fluxer.forked.io/invite/forked>. **Also [here](https://fluxer.forked.io/invite/w33kend)**; not https://example.org/invite/abc",
    );
    assert!(
        mask_invite_links(&app, &content).is_none(),
        "nothing masked while off"
    );
    let texts = window_texts(&app, &local);
    assert!(has(&texts, "Go to community"), "{texts:?}");
    streaming(&mut app, true);
    let masked = mask_invite_links(&app, &content).expect("masked");
    let spans = spans(&masked, &render_ctx());
    let drawn: String = spans.iter().map(|span| span.text.as_str()).collect();
    assert_eq!(
        drawn,
        format!(
            "Come over: {INVITE_LINK_MASKED}, or {INVITE_LINK_MASKED}. Also {INVITE_LINK_MASKED}; not https://example.org/invite/abc"
        )
    );
    for span in spans.iter().filter(|span| span.text == INVITE_LINK_MASKED) {
        // Link-coloured, nothing to open.
        assert!(span.link.is_none() && span.color.is_some(), "{span:?}");
    }
    assert!(
        spans
            .iter()
            .any(|span| span.link.as_deref() == Some("https://example.org/invite/abc")),
        "another site's link stays: {spans:?}"
    );
    let texts = window_texts(&app, &local);
    assert!(has(&texts, invite_card::INVITE_MASKED), "{texts:?}");
    assert!(has(&texts, invite_card::INVITE_MASKED_HELP), "{texts:?}");
    for card_text in [
        "Go to community",
        "Join community",
        "2 online",
        "Weekend plans",
        "Unknown invite",
    ] {
        assert!(!has(&texts, card_text), "{card_text:?}: {texts:?}");
    }

    // The invite modal.
    let mut modal_app = dailyuse();
    let modal_local = with_invite_modal(&mut modal_app);
    let link = invite_modal::model(&modal_app, &invite_modal::State::default())
        .and_then(|view| match view.body {
            invite_modal::Body::Friends(friends) => friends.link,
            _ => None,
        })
        .expect("the default invite's link");
    let texts = window_texts(&modal_app, &modal_local);
    assert!(has(&texts, &link) && has(&texts, "Or send an invite link to a friend:"));
    streaming(&mut modal_app, true);
    let texts = window_texts(&modal_app, &modal_local);
    assert!(!mentions(&texts, &link), "{texts:?}");
    assert!(has(&texts, invite_modal::LINK_HIDDEN), "{texts:?}");
    assert!(has(&texts, invite_modal::LINK_HIDDEN_LABEL), "{texts:?}");

    // The community's (and a channel's: the same list) invites.
    let mut list = invites_tab();
    let codes = ["forked", "Hq7mPz2K", "tmpVisit"];
    let shown: Vec<String> = invites_frame_texts(&list)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    for code in codes {
        assert!(has(&shown, code), "{code}: {shown:?}");
    }
    streaming(&mut list, true);
    let shown: Vec<String> = invites_frame_texts(&list)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    for code in codes {
        assert!(!has(&shown, code), "{code}: {shown:?}");
    }
    assert_eq!(
        shown
            .iter()
            .filter(|text| *text == invite_list::INVITE_HIDDEN)
            .count(),
        // The row and its hover layer.
        2 * codes.len(),
        "{shown:?}"
    );
}

#[test]
fn copy_invite_is_disabled_while_masked() {
    // The modal's "Copy".
    let mut app = dailyuse();
    let mut local = with_invite_modal(&mut app);
    let messages = click_window(&app, &local, invite_modal::COPY);
    let actions = main_actions(&app, &mut local.clone(), messages);
    assert!(
        debug(&actions).contains("Invite(Copy)"),
        "unmasked: {actions:?}"
    );
    streaming(&mut app, true);
    let messages = click_window(&app, &local, invite_modal::COPY);
    let actions = main_actions(&app, &mut local, messages);
    assert!(!debug(&actions).contains("Invite(Copy)"), "{actions:?}");
    // Even a "Copy" sent anyway copies nothing.
    assert!(
        invite_modal::update(
            &mut invite_modal::State::default(),
            invite_modal::Message::Copy,
            &app
        )
        .is_empty()
    );

    // The list's copy button.
    let mut list = invites_tab();
    let clicked = click_row_copy(&list, "Hq7mPz2K");
    assert!(
        format!("{clicked:?}").contains("Copy(\"Hq7mPz2K\")"),
        "unmasked: {clicked:?}"
    );
    streaming(&mut list, true);
    let clicked = click_row_copy(&list, invite_list::INVITE_HIDDEN);
    assert!(!format!("{clicked:?}").contains("Copy("), "{clicked:?}");
}

// --- Personal information ---------------------------------------------------------------

#[test]
fn notes_hidden_and_add_note_absent() {
    let mut app = dailyuse();
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(GRACE),
            guild_id: Some(GUILD),
            tab: ProfileTab::Overview,
        },
    );
    let profile: UserProfileResponse = serde_json::from_str(GRACE_PROFILE).expect("profile");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(GRACE),
        guild_id: Some(GUILD),
        profile: Box::new(profile),
    }));
    let local = Local::default();
    let note_shown = |app: &App| {
        let texts = window_texts(app, &local);
        has(&texts, "Note") && has(&texts, "Click to add a note")
    };
    let add_note = |app: &App| {
        let target = menus::Target::User(menus::user::member(app, Snowflake(GRACE)));
        menus::model(app, target)
            .groups
            .iter()
            .flatten()
            .any(|item| item.id.as_str() == "add-note")
    };
    assert!(note_shown(&app));
    assert!(add_note(&app));
    streaming(&mut app, true);
    assert!(!note_shown(&app));
    assert!(!add_note(&app));
    // The DM's menu too.
    let dm = menus::model(&app, menus::Target::Dm(common::DM_ADA));
    assert!(
        !dm.groups
            .iter()
            .flatten()
            .any(|item| item.id.as_str() == "add-note"),
        "{dm:?}"
    );
}

#[test]
fn tray_and_title_carry_no_name() {
    let mut app = dailyuse();
    app.apply(CoreEvent::Shell(ShellEvent::TrayAvailability(
        TrayAvailability::Available,
    )));
    user(&mut app, UserAction::SelectGuild(None));
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    assert!(
        window_title(&app, DEV).starts_with('@'),
        "{}",
        window_title(&app, DEV)
    );
    streaming(&mut app, true);
    assert_eq!(window_title(&app, DEV), "Aurora dev 5817ae6c0d1e");
    user(&mut app, UserAction::SelectChannel(WEEKEND));
    assert_eq!(window_title(&app, DEV), "Aurora dev 5817ae6c0d1e");
    // A community's channel is not a person's: it stays named.
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    assert!(
        window_title(&app, DEV).starts_with("#general | "),
        "{}",
        window_title(&app, DEV)
    );

    // The tray, in a group DM call: no user's name, no group name (`shell::tray`).
    app.voice.connection = flaxative_core::voice::VoiceConnection::Connected {
        target: flaxative_core::voice::VoiceTarget {
            guild_id: None,
            channel_id: WEEKEND,
        },
        connection_id: "amber-kestrel".to_owned(),
        endpoint: "wss://livekit.example".to_owned(),
        since: fluxer_proto::Timestamp::UNIX_EPOCH,
    };
    let tray = flaxative_core::shell::tray::tray_model(&flaxative_core::ClientView::solo(&app))
        .expect("a tray");
    let mut labels = vec![tray.tooltip.clone()];
    fn walk(items: &[TrayItem], out: &mut Vec<String>) {
        for item in items {
            match item {
                TrayItem::Action { label, .. } | TrayItem::Radio { label, .. } => {
                    out.push(label.clone());
                }
                TrayItem::Submenu { label, items } => {
                    out.push(label.clone());
                    walk(items, out);
                }
                TrayItem::Separator => {}
            }
        }
    }
    walk(&tray.menu, &mut labels);
    assert!(
        labels.iter().any(|label| label == "Disconnect from voice"),
        "{labels:?}"
    );
    let me = app.session.user().expect("logged in").clone();
    for name in ["Weekend plans", "Ada", "grace", me.username.as_str()] {
        assert!(
            !labels.iter().any(|label| label.contains(name)),
            "{name:?} in {labels:?}"
        );
    }
}

// --- The bar ----------------------------------------------------------------------------

#[test]
fn bar_shown_while_active_and_turn_off_works() {
    let mut app = dailyuse();
    let mut local = Local::default();
    assert!(!has(&window_texts(&app, &local), streamer_bar::MESSAGE));

    // On because a capture program runs: "auto" and the fake's answer.
    switch(&mut app, StreamerKey::AutoEnable, true);
    assert!(!has(&window_texts(&app, &local), streamer_bar::MESSAGE));
    app.apply(CoreEvent::Streamer(StreamerEvent::Detected(true)));
    let texts = window_texts(&app, &local);
    assert!(has(&texts, "Streaming privacy is on."), "{texts:?}");
    assert!(has(&texts, "Turn off"), "{texts:?}");

    let messages = click_window(&app, &local, streamer_bar::TURN_OFF);
    assert!(
        format!("{messages:?}").contains("TurnOffStreamingPrivacy"),
        "{messages:?}"
    );
    // (The message list's own messages of the frame aside.)
    let actions: Vec<UserAction> = main_actions(&app, &mut local, messages)
        .into_iter()
        .filter(|action| matches!(action, UserAction::Settings(_)))
        .collect();
    assert_eq!(debug(&actions), debug(&[streamer_bar::turn_off()]));
    let mut effects = Vec::new();
    for action in actions {
        effects.extend(app.apply(CoreEvent::User(action)));
    }
    // Both the switch and "auto" are off: the detector stops, the bar goes.
    let settings = app.machine.settings.as_ref().expect("settings");
    assert!(!settings.streamer.enabled && !settings.streamer.auto_enable);
    assert_eq!(watches(&effects), [false]);
    assert!(!has(&window_texts(&app, &local), streamer_bar::MESSAGE));

    // On by hand: the bar again.
    streaming(&mut app, true);
    assert!(has(&window_texts(&app, &local), streamer_bar::MESSAGE));
}

#[test]
fn everything_returns_when_off() {
    let mut app = dailyuse();
    let mut modal_app = dailyuse();
    let modal_local = with_invite_modal(&mut modal_app);
    let local = Local::default();
    let before = window_texts(&app, &local);
    let modal_before = window_texts(&modal_app, &modal_local);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AccountSecurity)),
    );
    let panels_before = settings::model(&app).panels;
    user(&mut app, UserAction::CloseSettings);

    for app in [&mut app, &mut modal_app] {
        streaming(app, true);
        streaming(app, false);
    }
    assert_eq!(window_texts(&app, &local), before);
    assert_eq!(window_texts(&modal_app, &modal_local), modal_before);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AccountSecurity)),
    );
    assert_eq!(settings::model(&app).panels, panels_before);
    assert!(!panels_before.contains(&Panel::StreamerGate));
}

// --- #1244: connections, and invite links in plain-text previews ------------------------

/// Grace's profile answered for the modal (`modal`) or the popout.
fn grace_profile(app: &mut App, modal: bool) {
    let action = if modal {
        UserAction::OpenProfileModal {
            user_id: Snowflake(GRACE),
            guild_id: Some(GUILD),
            tab: ProfileTab::Overview,
        }
    } else {
        UserAction::OpenProfile {
            user_id: Snowflake(GRACE),
            guild_id: Some(GUILD),
            anchor: flaxative_core::ProfileAnchor {
                x: 1024.0,
                y: 132.0,
                width: 248.0,
                height: 40.0,
            },
        }
    };
    user(app, action);
    let profile: UserProfileResponse = serde_json::from_str(GRACE_PROFILE).expect("profile");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(GRACE),
        guild_id: Some(GUILD),
        profile: Box::new(profile),
    }));
}

/// "Mask private account details like email, linked accounts, and notes": the connections go
/// from the profile modal and the popout (`UserProfileConnections` returns nothing,
/// `UserProfileShared.tsx:515-517`), and come back when it is off.
#[test]
fn connections_hidden_while_personal_information_is_masked() {
    use flaxative_ui::screens::main::profile_popout::{self, Section};
    let mut app = dailyuse();
    grace_profile(&mut app, true);
    let local = Local::default();
    let connections_shown = |app: &App| {
        let texts = window_texts(app, &local);
        has(&texts, "Connections") && has(&texts, "grace.forked.io")
    };
    assert!(connections_shown(&app));
    streaming(&mut app, true);
    assert!(!connections_shown(&app));
    let texts = window_texts(&app, &local);
    assert!(!mentions(&texts, "grace.dev"), "{texts:?}");
    // Invite links alone masked: the connections stay.
    switch(&mut app, StreamerKey::HidePersonalInformation, false);
    assert!(connections_shown(&app));
    switch(&mut app, StreamerKey::HidePersonalInformation, true);
    streaming(&mut app, false);
    assert!(connections_shown(&app));

    let mut app = dailyuse();
    grace_profile(&mut app, false);
    let popout_sections = |app: &App| {
        let popout = flaxative_core::selectors::profile::popout(app).expect("the popout");
        profile_popout::sections_in(&popout, app)
    };
    assert!(popout_sections(&app).contains(&Section::Connections));
    streaming(&mut app, true);
    let sections = popout_sections(&app);
    assert!(!sections.contains(&Section::Connections), "{sections:?}");
    assert!(sections.contains(&Section::MemberSince), "{sections:?}");
    streaming(&mut app, false);
    assert!(popout_sections(&app).contains(&Section::Connections));
}

/// The DM list's preview with "DM message previews" at "All": a DM whose last message has
/// an invite link of this instance.
fn dm_preview_with(content: &str) -> App {
    use flaxative_core::settings::queue::PrefsChange;
    let mut app = common::dm_previews_app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(uuid::Uuid::from_u128(7), "status-token".to_owned()),
        cached_ready: None,
    }));
    user(
        &mut app,
        UserAction::Settings(SettingsAction::WritePrefs(vec![
            PrefsChange::DmMessagePreviewMode(fluxer_proto::prefs::DmPreview::All.into()),
        ])),
    );
    let frame = json!({"t": "MESSAGE_CREATE", "op": 0, "d": common::dm_message(
        DM_ADA,
        1_554_262_000_000_000_000,
        common::ADA,
        content,
    )});
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    app
}

/// What ada's preview draws: the nodes of `dms::preview_content` (#1229), compared with the
/// parse of the text it should read.
fn ada_preview(app: &App) -> Vec<fluxer_markdown_parser::Node> {
    use flaxative_ui::screens::main::dms;
    let row = dms::rows(app)
        .into_iter()
        .find(|row| row.channel_id == DM_ADA)
        .expect("ada's row");
    let text = dms::preview(app, &row).expect("a preview").text;
    dms::preview_content(app, &text)
}

fn drawn(text: &str) -> Vec<fluxer_markdown_parser::Node> {
    flaxative_ui::widgets::rich_text::parse_message(text)
}

/// Invite links in the DM list's preview read "Invite link masked while sharing", as the
/// original's restricted Markdown renderer draws them (`DMListItem.tsx:258-273` renders the
/// preview with `SafeMarkdown`, whose `LinkRenderer.tsx:760-766` masks invite links), bare,
/// wrapped in `<…>` or as a Markdown link; another site's `/invite/` link stays.
#[test]
fn invite_links_masked_in_the_dm_list_preview() {
    let content = "Join https://fluxer.forked.io/invite/lounge or <https://fluxer.forked.io/invite/w33kend> or [here](https://fluxer.forked.io/invite/forked), not https://example.org/invite/abc";
    let mut app = dm_preview_with(content);
    assert_eq!(ada_preview(&app), drawn(content));
    streaming(&mut app, true);
    assert_eq!(
        ada_preview(&app),
        drawn(&format!(
            "Join {INVITE_LINK_MASKED} or {INVITE_LINK_MASKED} or {INVITE_LINK_MASKED}, not https://example.org/invite/abc"
        ))
    );
    // Personal information alone masked: the links stay.
    switch(&mut app, StreamerKey::HideInviteLinks, false);
    assert_eq!(ada_preview(&app), drawn(content));
    switch(&mut app, StreamerKey::HideInviteLinks, true);
    streaming(&mut app, false);
    assert_eq!(ada_preview(&app), drawn(content));
    // A preview without an invite link is untouched while masked.
    let mut app = dm_preview_with("See https://example.org/docs **soon**");
    streaming(&mut app, true);
    assert_eq!(
        ada_preview(&app),
        drawn("See https://example.org/docs **soon**")
    );
    // The Markdown around a masked link is drawn as before (#1229).
    let mut app = dm_preview_with("**Come** to https://fluxer.forked.io/invite/lounge\n_tonight_");
    streaming(&mut app, true);
    assert_eq!(
        ada_preview(&app),
        drawn(&format!("**Come** to {INVITE_LINK_MASKED} _tonight_"))
    );
}

/// The message the thread-creation pane quotes (#1267): its invite links read "Invite link
/// masked while sharing" while streaming privacy masks them, as the original draws the
/// source with the message renderer (`ThreadCreatePane.tsx:172-181` `MessageComponent`,
/// whose `LinkRenderer.tsx:760-766` masks invite links).
#[test]
fn invite_links_masked_in_the_thread_creation_quote() {
    use flaxative_ui::screens::main::threads::create;
    let mut app = dailyuse();
    let lounge = Snowflake(1_554_264_092_858_908_999);
    let quoted = |app: &App| {
        let mut harness = Harness::sized(Size::new(420.0, 800.0));
        let state = create::State::new(GENERAL, Some(lounge));
        let mut frame = harness.frame(create::view(app, &state));
        harness.texts(&mut frame)
    };
    let texts = quoted(&app);
    assert!(
        has(&texts, "Come over: https://fluxer.forked.io/invite/lounge"),
        "{texts:?}"
    );
    streaming(&mut app, true);
    let texts = quoted(&app);
    assert!(
        has(&texts, &format!("Come over: {INVITE_LINK_MASKED}")),
        "{texts:?}"
    );
    assert!(!mentions(&texts, "/invite/lounge"), "{texts:?}");
    switch(&mut app, StreamerKey::HideInviteLinks, false);
    let texts = quoted(&app);
    assert!(
        has(&texts, "Come over: https://fluxer.forked.io/invite/lounge"),
        "{texts:?}"
    );
}
