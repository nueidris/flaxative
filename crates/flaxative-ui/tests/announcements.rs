//! Announcement channels in the UI (Text chat plan, Task 48; spec §18.2.4): "Publish" and
//! "Published" in the hover bar and the context menu at the original's position, the publish
//! confirm (Shift skips it), the publish nudge under the user's newest unpublished message,
//! the header's "Follow" button and the "Follow this channel" modal, and the crossposted
//! copies in the channels that follow (the "Community" badge, no reply line, the
//! source-deleted text, the community card).
//!
//! The store is the devserver `textchat` scenario's READY (`fixtures/gateway/textchat_ready.json`,
//! where the user, charlie, is a moderator of Forked with MANAGE_MESSAGES and MANAGE_WEBHOOKS)
//! driven through `App::apply`. Nothing here builds a renderer; the pictures are the
//! `announcement_publish`, `announcement_nudge`, `follow_modal` and `crosspost_copy`
//! screenshot tests.

use flaxative_core::chat::MessageAction;
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, UserAction};
use flaxative_ui::screens::main::announcements::{
    self, State, crosspost_card, follow, nudge, publish,
};
use flaxative_ui::screens::main::message_actions::{self, confirm, hover_bar, menu};
use flaxative_ui::widgets::message_row::{self, RowCtx};
use fluxer_proto::{GatewayEvent, Message as ProtoMessage, Snowflake};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};
use url::Url;

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const CROSSPOST_SOURCE: &str = include_str!("../../../fixtures/rest/crosspost_source.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
/// #releases, the announcement channel.
const RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
const MODERATORS: &str = "1554245932155928576";
const ME: &str = "1554240000000000001";
const ADA: &str = "1554240000000000002";
/// The user's published release note in #releases.
const PUBLISHED: Snowflake = Snowflake(1_554_249_000_000_000_400);
/// Ada's message in #releases.
const ADAS: Snowflake = Snowflake(1_554_249_000_000_000_401);
/// The user's newest message in #releases, not published yet.
const MINE: Snowflake = Snowflake(1_554_249_000_000_000_402);
/// A crossposted copy in #general, from another community.
const COPY: Snowflake = Snowflake(1_554_249_000_000_000_500);
/// The community the copy came from (not joined).
const SOURCE_GUILD: Snowflake = Snowflake(1_554_300_000_000_000_001);

const MANAGE_MESSAGES: u64 = 1 << 13;
const MANAGE_WEBHOOKS: u64 = 1 << 29;
/// `MessageFlags`.
const CROSSPOSTED: u64 = 1;
const IS_CROSSPOST: u64 = 1 << 1;
const SOURCE_MESSAGE_DELETED: u64 = 1 << 3;

fn dispatch(frame: &Value) -> GatewayEvent {
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn author(id: &str, username: &str) -> Value {
    json!({ "id": id, "username": username, "discriminator": "0000", "avatar": null })
}

fn message(
    id: Snowflake,
    channel: Snowflake,
    author: Value,
    content: &str,
    extra: &Value,
) -> ProtoMessage {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": author,
        "type": 0,
        "flags": 0,
        "content": content,
        "timestamp": "2026-11-11T13:50:00Z",
    });
    if let (Some(value), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, field) in extra {
            value.insert(key.clone(), field.clone());
        }
    }
    serde_json::from_value(value).expect("a message")
}

/// The READY with the moderators' permissions changed by `edit`.
fn ready_with(edit: impl Fn(u64) -> u64) -> Value {
    let mut frame: Value = serde_json::from_str(READY).expect("the textchat READY");
    for role in frame["d"]["guilds"][0]["roles"]
        .as_array_mut()
        .expect("roles")
    {
        if role["id"] == json!(MODERATORS) {
            let permissions: u64 = role["permissions"]
                .as_str()
                .expect("permissions")
                .parse()
                .expect("a number");
            role["permissions"] = json!(edit(permissions).to_string());
        }
    }
    frame
}

/// Logged in with `ready`, #releases open with the user's published note, Ada's message and
/// the user's newest, unpublished one.
fn app_with(ready: &Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: secrecy::SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(ready)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(RELEASES)));
    // Newest first, as the server answers.
    let items = vec![
        message(
            MINE,
            RELEASES,
            author(ME, "charlie"),
            "0.4.1 is out: the reconnect fix.",
            &json!({}),
        ),
        message(
            ADAS,
            RELEASES,
            author(ADA, "ada"),
            "Changelog draft is up.",
            &json!({}),
        ),
        message(
            PUBLISHED,
            RELEASES,
            author(ME, "charlie"),
            "0.4.0 is out.",
            &json!({ "flags": CROSSPOSTED }),
        ),
    ];
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: RELEASES,
        before: None,
        items,
    }));
    app
}

fn app() -> App {
    app_with(&ready_with(|permissions| permissions))
}

fn bar(app: &App, channel: Snowflake, message: Snowflake, shift: bool) -> Vec<&'static str> {
    hover_bar::model(app, channel, message, shift)
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| match entry {
            hover_bar::BarEntry::Reaction(_) | hover_bar::BarEntry::Divider => None,
            hover_bar::BarEntry::Button(button) => Some(button.label),
        })
        .collect()
}

fn menu_labels(app: &App, channel: Snowflake, message: Snowflake) -> Vec<Vec<&'static str>> {
    menu::model(app, channel, message)
        .groups
        .iter()
        .map(|group| group.iter().map(|row| row.label).collect())
        .collect()
}

#[test]
fn publish_item_only_when_allowed() {
    let app = app();
    // `MessageActionBar.tsx:640-652`: after Forward, before the closing More or Delete.
    for (shift, last) in [(false, "More"), (true, "Delete message")] {
        let mine = bar(&app, RELEASES, MINE, shift);
        assert!(
            mine.ends_with(&["Forward", publish::PUBLISH, last]),
            "{mine:?}"
        );
    }
    // The moderator may publish Ada's message too (MANAGE_MESSAGES).
    assert!(bar(&app, RELEASES, ADAS, false).contains(&publish::PUBLISH));
    // `MessageContextMenu.tsx:584-591`: the interaction group, after Create thread.
    let groups = menu_labels(&app, RELEASES, MINE);
    let interaction = groups
        .iter()
        .find(|group| group.contains(&"Reply"))
        .expect("the interaction group");
    assert_eq!(interaction.last(), Some(&publish::PUBLISH), "{groups:?}");

    // Not in a text channel.
    let mut app = app;
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![message(
            Snowflake(1_554_249_000_000_000_403),
            GENERAL,
            author(ME, "charlie"),
            "hello",
            &json!({}),
        )],
    }));
    let general = Snowflake(1_554_249_000_000_000_403);
    assert!(!bar(&app, GENERAL, general, false).contains(&publish::PUBLISH));
    assert!(
        !menu_labels(&app, GENERAL, general)
            .concat()
            .contains(&publish::PUBLISH)
    );

    // Without MANAGE_MESSAGES only the user's own messages.
    let app = app_with(&ready_with(|permissions| permissions & !MANAGE_MESSAGES));
    assert!(bar(&app, RELEASES, MINE, false).contains(&publish::PUBLISH));
    assert!(!bar(&app, RELEASES, ADAS, false).contains(&publish::PUBLISH));
    assert!(
        !menu_labels(&app, RELEASES, ADAS)
            .concat()
            .contains(&publish::PUBLISH)
    );
}

#[test]
fn published_disabled_after_flag() {
    let mut app = app();
    let item = |app: &App, id| {
        hover_bar::model(app, RELEASES, id, false)
            .expect("a bar")
            .into_iter()
            .find_map(|entry| match entry {
                hover_bar::BarEntry::Button(button)
                    if matches!(
                        button.action,
                        MessageAction::Publish | MessageAction::Published
                    ) =>
                {
                    Some(button)
                }
                _ => None,
            })
            .expect("the publish item")
    };
    let published = item(&app, PUBLISHED);
    assert_eq!(published.label, publish::PUBLISHED);
    assert!(!published.enabled);
    // The menu leaves it out once published (`MessageActionMenu.tsx:308`).
    assert!(
        !menu_labels(&app, RELEASES, PUBLISHED)
            .concat()
            .iter()
            .any(|label| *label == publish::PUBLISH || *label == publish::PUBLISHED)
    );
    let mine = item(&app, MINE);
    assert_eq!(mine.label, publish::PUBLISH);
    assert!(mine.enabled);

    // The server's MESSAGE_UPDATE with CROSSPOSTED.
    let update = json!({
        "t": "MESSAGE_UPDATE",
        "d": {
            "id": MINE.to_string(),
            "channel_id": RELEASES.to_string(),
            "guild_id": GUILD.to_string(),
            "author": author(ME, "charlie"),
            "type": 0,
            "flags": CROSSPOSTED,
            "content": "0.4.1 is out: the reconnect fix.",
            "timestamp": "2026-11-11T13:50:00Z",
        }
    });
    app.apply(CoreEvent::Gateway(dispatch(&update)));
    let mine = item(&app, MINE);
    assert_eq!(mine.label, publish::PUBLISHED);
    assert!(!mine.enabled);
    // A disabled item does nothing.
    let mut state = message_actions::State::default();
    let outcome = message_actions::update(
        &mut state,
        message_actions::Message::Action {
            channel_id: RELEASES,
            message_id: MINE,
            action: MessageAction::Published,
            anchor: None,
        },
        &app,
    );
    assert!(outcome.actions.is_empty());
}

#[test]
fn publish_confirm_strings_and_shift() {
    let mut app = app();
    let mut state = message_actions::State::default();
    let click = |state: &mut message_actions::State, app: &App| {
        message_actions::update(
            state,
            message_actions::Message::Action {
                channel_id: RELEASES,
                message_id: MINE,
                action: MessageAction::Publish,
                anchor: None,
            },
            app,
        )
        .actions
    };
    let actions = click(&mut state, &app);
    assert_actions!(
        actions,
        [UserAction::Crosspost {
            channel_id: RELEASES,
            message_id: MINE,
            confirmed: false,
        }]
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let shown = confirm::model(&app, &state).expect("the publish confirm");
    assert_eq!(shown.kind, confirm::Kind::Crosspost);
    // `MessageCrosspostConfirmModal.tsx`.
    assert_eq!(shown.title, publish::CONFIRM_TITLE);
    assert_eq!(shown.title, "Publish this message?");
    assert_eq!(
        shown.body,
        "Every community that follows this channel gets a copy. If you edit or delete it \
         later, the copies change too."
    );
    assert_eq!(shown.primary, "Publish");
    assert!(!shown.danger);
    assert!(shown.shift_tip);
    assert!(shown.preview);
    assert_actions!(
        confirm::update(&mut state, confirm::Message::Confirm, &app),
        [UserAction::Crosspost {
            channel_id: RELEASES,
            message_id: MINE,
            confirmed: true,
        }]
    );

    // With Shift held the click publishes at once.
    let mut state = message_actions::State {
        shift: true,
        ..message_actions::State::default()
    };
    assert_actions!(
        click(&mut state, &app),
        [UserAction::Crosspost {
            channel_id: RELEASES,
            message_id: MINE,
            confirmed: true,
        }]
    );
}

#[test]
fn nudge_dismiss_and_dont_show_again() {
    let mut app = app();
    // Under the user's newest unpublished message only.
    assert!(nudge::shows(&app, RELEASES, MINE));
    assert!(!nudge::shows(&app, RELEASES, ADAS));
    assert!(!nudge::shows(&app, RELEASES, PUBLISHED));
    // `CrosspostPublishNudge.tsx`.
    assert_eq!(nudge::LABEL, "Not sent to followers yet.");
    assert_eq!(nudge::PUBLISH, "Publish");
    assert_eq!(nudge::DONT_SHOW_AGAIN, "Don't show again");
    assert_eq!(nudge::DISMISS, "Dismiss");

    let mut state = State::default();
    // "Publish" asks, unless Shift is held.
    assert_actions!(
        announcements::update(
            &mut state,
            announcements::Message::Nudge(nudge::Message::Publish {
                channel_id: RELEASES,
                message_id: MINE,
            }),
            &app,
            false,
        ),
        [UserAction::Crosspost {
            channel_id: RELEASES,
            message_id: MINE,
            confirmed: false,
        }]
    );
    assert_actions!(
        announcements::update(
            &mut state,
            announcements::Message::Nudge(nudge::Message::Publish {
                channel_id: RELEASES,
                message_id: MINE,
            }),
            &app,
            true,
        ),
        [UserAction::Crosspost {
            channel_id: RELEASES,
            message_id: MINE,
            confirmed: true,
        }]
    );

    // The X closes it for this message.
    let dismiss = announcements::update(
        &mut state,
        announcements::Message::Nudge(nudge::Message::Dismiss),
        &app,
        false,
    );
    assert_actions!(
        dismiss,
        [UserAction::DismissCrosspostNudge { forever: false }]
    );
    for action in dismiss {
        app.apply(CoreEvent::User(action));
    }
    assert!(!nudge::shows(&app, RELEASES, MINE));

    // A newer message brings it back; "Don't show again" turns it off for good.
    let newer = Snowflake(1_554_249_000_000_000_410);
    let create = json!({
        "t": "MESSAGE_CREATE",
        "d": {
            "id": newer.to_string(),
            "channel_id": RELEASES.to_string(),
            "guild_id": GUILD.to_string(),
            "author": author(ME, "charlie"),
            "type": 0,
            "flags": 0,
            "content": "0.4.2 too.",
            "timestamp": "2026-11-11T13:55:00Z",
        }
    });
    app.apply(CoreEvent::Gateway(dispatch(&create)));
    assert!(nudge::shows(&app, RELEASES, newer));
    let forever = announcements::update(
        &mut state,
        announcements::Message::Nudge(nudge::Message::DontShowAgain),
        &app,
        false,
    );
    assert_actions!(
        forever,
        [UserAction::DismissCrosspostNudge { forever: true }]
    );
    for action in forever {
        app.apply(CoreEvent::User(action));
    }
    assert!(!nudge::shows(&app, RELEASES, newer));
}

#[test]
fn follow_button_needs_manage_webhooks() {
    let app = app();
    // `ChannelFollowButton.tsx`, `ChannelFollowUtils.ts`.
    assert_eq!(follow::FOLLOW, "Follow");
    assert_eq!(follow::FOLLOW_CHANNEL, "Follow channel");
    assert!(follow::shows_button(&app, RELEASES));
    // Only on announcement channels.
    assert!(!follow::shows_button(&app, GENERAL));
    assert!(!follow::shows_button(&app, ANNOUNCEMENTS));
    // MANAGE_WEBHOOKS in no guild: no button.
    let app = app_with(&ready_with(|permissions| permissions & !MANAGE_WEBHOOKS));
    assert!(!follow::shows_button(&app, RELEASES));

    // The button opens the modal on the channel.
    let app = self::app();
    let mut state = State::default();
    let actions = announcements::update(
        &mut state,
        announcements::Message::OpenFollow(RELEASES),
        &app,
        false,
    );
    assert!(actions.is_empty());
    assert_eq!(
        state.follow.as_ref().map(|follow| follow.channel_id),
        Some(RELEASES)
    );
}

#[test]
fn follow_modal_targets() {
    let app = app();
    let mut state = State::default();
    let _ = announcements::update(
        &mut state,
        announcements::Message::OpenFollow(RELEASES),
        &app,
        false,
    );
    let shown = follow::model(&app, state.follow.as_ref().expect("open"));
    // `ChannelFollowModal.tsx`.
    assert_eq!(follow::TITLE, "Follow this channel");
    assert_eq!(follow::COMMUNITY, "Community");
    assert_eq!(follow::CHANNEL, "Channel");
    assert_eq!(follow::SELECT_COMMUNITY, "Select a community");
    assert_eq!(follow::SELECT_CHANNEL, "Select a channel");
    assert_eq!(shown.source.as_deref(), Some("releases"));
    assert_eq!(
        shown
            .guilds
            .iter()
            .map(|option| option.name.as_str())
            .collect::<Vec<_>>(),
        ["Forked"]
    );
    assert!(shown.channels.is_empty());
    assert!(shown.guild.is_none() && shown.channel.is_none());
    assert!(!shown.can_submit);
    assert!(!shown.empty);

    let send = |state: &mut State, message| {
        announcements::update(state, announcements::Message::Follow(message), &app, false)
    };
    // Submitting without a channel does nothing.
    assert!(send(&mut state, follow::Message::Submit).is_empty());
    let _ = send(
        &mut state,
        follow::Message::TogglePicker(follow::Picker::Community),
    );
    assert_eq!(
        state.follow.as_ref().and_then(|follow| follow.open),
        Some(follow::Picker::Community)
    );
    let _ = send(&mut state, follow::Message::PickGuild(GUILD));
    let shown = follow::model(&app, state.follow.as_ref().expect("open"));
    assert_eq!(shown.guild.as_ref().map(|option| option.id), Some(GUILD));
    assert_eq!(state.follow.as_ref().and_then(|follow| follow.open), None);
    // The guild's text channels where the user has MANAGE_WEBHOOKS (not #releases, an
    // announcement channel; not the forum, the link channel or voice).
    assert_eq!(
        shown
            .channels
            .iter()
            .map(|option| option.id)
            .collect::<Vec<_>>(),
        [GENERAL, ANNOUNCEMENTS]
    );
    assert!(!shown.can_submit);
    let _ = send(&mut state, follow::Message::PickChannel(ANNOUNCEMENTS));
    let shown = follow::model(&app, state.follow.as_ref().expect("open"));
    assert!(shown.can_submit);
    assert_eq!(
        shown.channel.as_ref().map(|option| option.name.as_str()),
        Some("announcements")
    );
    // Choosing the community again clears the channel.
    let _ = send(&mut state, follow::Message::PickGuild(GUILD));
    assert!(
        follow::model(&app, state.follow.as_ref().expect("open"))
            .channel
            .is_none()
    );
    let _ = send(&mut state, follow::Message::PickChannel(GENERAL));
    assert_actions!(
        send(&mut state, follow::Message::Submit),
        [UserAction::FollowChannel {
            channel_id: RELEASES,
            target_channel_id: GENERAL,
        }]
    );
    assert!(state.follow.is_none(), "the modal closes");

    // Cancel closes it without a word to the store.
    let _ = announcements::update(
        &mut state,
        announcements::Message::OpenFollow(RELEASES),
        &app,
        false,
    );
    assert!(send(&mut state, follow::Message::Cancel).is_empty());
    assert!(state.follow.is_none());

    // Without MANAGE_WEBHOOKS anywhere the modal says so.
    let app = app_with(&ready_with(|permissions| permissions & !MANAGE_WEBHOOKS));
    let shown = follow::model(&app, &follow::State::new(RELEASES));
    assert!(shown.empty);
    assert!(shown.guilds.is_empty());
    assert!(!shown.can_submit);
}

/// #general with a crossposted copy from another community, as the server sends it: a
/// webhook author, `IS_CROSSPOST`, a reference to the source message.
fn with_copy(app: &mut App, flags: u64, source_guild: Snowflake) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    let copy = message(
        COPY,
        GENERAL,
        json!({
            "id": "1554300000000000099",
            "username": "Fluxer News #announcements",
            "discriminator": "0000",
            "avatar": null,
        }),
        "Fluxer 2.0 is out.",
        &json!({
            "flags": flags,
            "webhook_id": "1554300000000000099",
            "message_reference": {
                "channel_id": "1554300000000000002",
                "guild_id": source_guild.to_string(),
                "message_id": "1554300000000000003",
                "type": 0,
            },
        }),
    );
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![copy],
    }))
}

fn copy_record(app: &App) -> &flaxative_core::MessageRecord {
    app.messages.by_channel[&GENERAL]
        .items
        .get(&COPY)
        .expect("the copy")
}

fn row_model(app: &App) -> message_row::RowModel {
    let spoilers = BTreeSet::new();
    let attachments = HashSet::new();
    let ctx = RowCtx {
        app,
        guild: Some(GUILD),
        utc_offset: time::UtcOffset::UTC,
        now_unix: 0,
        media: None,
        nodes: None,
        revealed_spoilers: &spoilers,
        revealed_attachments: &attachments,
        selection: flaxative_ui::widgets::text_selection::RowSelection::Off,
        poll: None,
    };
    message_row::model(copy_record(app), false, &ctx)
}

#[test]
fn crosspost_copy_badge_and_card_states() {
    let mut app = app();
    let effects = with_copy(&mut app, IS_CROSSPOST, SOURCE_GUILD);
    let source_request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if format!("{req:?}").contains("CrosspostSource") => Some(*id),
            _ => None,
        })
        .expect("the source is fetched");

    // `UserMessage.tsx:527-531`, `ChannelUserTag.tsx`: the "Community" badge, no reply line.
    let row = row_model(&app);
    assert_eq!(row.tag, Some(crosspost_card::COMMUNITY_TAG));
    assert_eq!(crosspost_card::COMMUNITY_TAG, "Community");
    assert!(!row.reply_line);
    assert!(!row.source_deleted);

    // The author opens the card (`MessageUsername.tsx`, `MessageAvatar.tsx`), not the
    // profile; loading until the source comes.
    let open = message_row::author_click(copy_record(&app), iced::Rectangle::default());
    assert!(matches!(
        open,
        message_row::Message::OpenCrosspostCard { message_id, .. } if message_id == COPY
    ));
    let card = crosspost_card::model(&app, GENERAL, COPY).expect("a card");
    assert_eq!(card.state, crosspost_card::CardState::Loading);
    // `getCrosspostSourceDisplayName`: the author without its channel.
    assert_eq!(card.name, "Fluxer News");
    assert_eq!(card.action, None);

    // The source: its name, description, counts; "Join community" when discoverable.
    let source: fluxer_proto::models::CrosspostSource =
        serde_json::from_str(CROSSPOST_SOURCE).expect("crosspost_source fixture");
    let source_guild = source.guild.id;
    app.apply(CoreEvent::Api(ApiResult::CrosspostSource {
        channel_id: GENERAL,
        message_id: COPY,
        source: source.clone(),
    }));
    let card = crosspost_card::model(&app, GENERAL, COPY).expect("a card");
    assert_eq!(card.state, crosspost_card::CardState::Ready);
    assert_eq!(card.name, source.guild.name);
    assert_eq!(card.description, source.guild.description);
    assert_eq!(
        card.online.is_some(),
        source.guild.approximate_presence_count.is_some()
            && source.guild.approximate_member_count.is_some()
    );
    assert_eq!(
        card.action,
        source
            .guild
            .discoverable
            .then_some(crosspost_card::CardAction::Join(source_guild))
    );

    // 404: the community is gone; another failure: try again later.
    let mut gone = self::app();
    let effects = with_copy(&mut gone, IS_CROSSPOST, SOURCE_GUILD);
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if format!("{req:?}").contains("CrosspostSource") => Some(*id),
            _ => None,
        })
        .expect("the source is fetched");
    gone.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 404,
            code: None,
            message: String::new(),
        },
    });
    let card = crosspost_card::model(&gone, GENERAL, COPY).expect("a card");
    assert_eq!(card.state, crosspost_card::CardState::Unavailable);
    assert_eq!(card.notice, Some("This community is no longer available"));
    let _ = source_request;
    let mut failed = self::app();
    let effects = with_copy(&mut failed, IS_CROSSPOST, SOURCE_GUILD);
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if format!("{req:?}").contains("CrosspostSource") => Some(*id),
            _ => None,
        })
        .expect("the source is fetched");
    failed.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 500,
            code: None,
            message: String::new(),
        },
    });
    let card = crosspost_card::model(&failed, GENERAL, COPY).expect("a card");
    assert_eq!(card.state, crosspost_card::CardState::Failed);
    assert_eq!(
        card.notice,
        Some("Couldn't load this community. Try again in a moment.")
    );

    // From a community the user is in: "Go to community", which selects it.
    let mut joined = self::app();
    let _ = with_copy(&mut joined, IS_CROSSPOST, GUILD);
    let card = crosspost_card::model(&joined, GENERAL, COPY).expect("a card");
    assert_eq!(card.name, "Forked");
    assert_eq!(card.action, Some(crosspost_card::CardAction::GoTo(GUILD)));
    let mut state = State::default();
    let _ = announcements::update(
        &mut state,
        announcements::Message::OpenCard {
            channel_id: GENERAL,
            message_id: COPY,
            bounds: iced::Rectangle::default(),
        },
        &joined,
        false,
    );
    assert!(state.card.is_some());
    assert_actions!(
        announcements::update(
            &mut state,
            announcements::Message::Card(crosspost_card::Message::GoTo(GUILD)),
            &joined,
            false,
        ),
        [UserAction::OpenGuild(GUILD)]
    );
    assert!(state.card.is_none(), "the card closes");

    // The source message was deleted: the copy's text says so (`UserMessage.tsx:74`).
    let mut deleted = self::app();
    let _ = with_copy(
        &mut deleted,
        IS_CROSSPOST | SOURCE_MESSAGE_DELETED,
        SOURCE_GUILD,
    );
    let row = row_model(&deleted);
    assert!(row.source_deleted);
    assert_eq!(crosspost_card::SOURCE_DELETED, "[Original message deleted]");
    assert_eq!(
        message_row::displayed_content(&copy_record(&deleted).message),
        "[Original message deleted]"
    );

    // An ordinary reply keeps its reply line and the profile on its author.
    let mut plain = self::app();
    let _ = with_copy(&mut plain, 0, SOURCE_GUILD);
    let row = row_model(&plain);
    assert_eq!(row.tag, None);
    assert!(row.reply_line);
    assert!(crosspost_card::model(&plain, GENERAL, COPY).is_none());
    assert!(matches!(
        message_row::author_click(copy_record(&plain), iced::Rectangle::default()),
        message_row::Message::OpenProfile { .. }
    ));
}
