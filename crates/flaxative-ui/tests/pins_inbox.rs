//! The pins popout and the inbox popout (Text chat 30; spec §3.7, §9.7). Models and updates
//! only: no renderer, so these run on Windows too.

use flaxative_core::chat::InboxTab;
use flaxative_core::chat::favorites::{Action, Reply, copy, visible};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, EffectId, UserAction,
};
use flaxative_ui::screens::main::message_actions::{State, confirm};
use flaxative_ui::screens::main::{inbox, pins};
use fluxer_proto::models::{PinsPage, SavedMessage};
use fluxer_proto::{GatewayEvent, Message, Permissions, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const PINS_PAGE: &str = include_str!("../../../fixtures/rest/pins_page.json");
const SAVED: &str = include_str!("../../../fixtures/rest/saved_messages.json");
const MENTIONS: &str = include_str!("../../../fixtures/rest/mentions.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const GROUP_DM: Snowflake = Snowflake(1_554_246_065_299_914_760);
const PINNED: Snowflake = Snowflake(1_554_250_000_000_000_002);

fn same(actual: &[UserAction], expected: &[UserAction]) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

/// Logged in as charlie (a moderator of "Forked") with `channel` open.
fn app_in(guild: Option<Snowflake>, channel: Snowflake) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    apply(
        &mut app,
        vec![UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        }],
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    apply(
        &mut app,
        vec![
            UserAction::SelectGuild(guild),
            UserAction::SelectChannel(channel),
        ],
    );
    app
}

/// `channel`'s pins popout opened and its first page answered with `page`.
fn pins_open(app: &mut App, channel: Snowflake, page: PinsPage) {
    apply(app, vec![UserAction::OpenPins(channel)]);
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: channel,
        before: None,
        page,
    }));
}

fn fixture_pins() -> PinsPage {
    serde_json::from_str(PINS_PAGE).expect("pins_page.json")
}

#[test]
fn pins_infinite_load_at_80_percent() {
    // The original's rule: (scrollTop + offsetHeight) / scrollHeight > 0.8.
    assert!(!pins::past_load_point(0.0, 400.0, 1000.0));
    assert!(!pins::past_load_point(400.0, 400.0, 1000.0));
    assert!(pins::past_load_point(401.0, 400.0, 1000.0));
    assert!(
        !pins::past_load_point(0.0, 0.0, 0.0),
        "nothing laid out yet"
    );

    let mut app = app_in(Some(GUILD), GENERAL);
    pins_open(&mut app, GENERAL, fixture_pins());
    let model = pins::model(&app).expect("the popout is open");
    assert!(model.has_more, "the fixture's page says there is more");

    let near_end = pins::Message::Scrolled {
        offset: 500.0,
        viewport: 400.0,
        content: 1000.0,
    };
    let actions = pins::update(near_end.clone(), &app, &mut State::default());
    same(&actions, &[UserAction::LoadMorePins]);
    let top = pins::Message::Scrolled {
        offset: 0.0,
        viewport: 400.0,
        content: 1000.0,
    };
    assert!(pins::update(top, &app, &mut State::default()).is_empty());

    // While the next page loads, and once there is no more, nothing is asked.
    apply(&mut app, actions);
    assert!(pins::model(&app).expect("open").loading);
    assert!(pins::update(near_end.clone(), &app, &mut State::default()).is_empty());
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: GENERAL,
        before: Some(fixture_pins().items[0].pinned_at),
        page: PinsPage {
            items: Vec::new(),
            has_more: false,
        },
    }));
    assert!(pins::update(near_end, &app, &mut State::default()).is_empty());
}

#[test]
fn pins_end_state_strings_guild_vs_dm() {
    let mut app = app_in(Some(GUILD), GENERAL);
    pins_open(
        &mut app,
        GENERAL,
        PinsPage {
            has_more: false,
            ..fixture_pins()
        },
    );
    let model = pins::model(&app).expect("open");
    assert_eq!(model.title, "Pinned messages");
    assert_eq!(model.cards.len(), 1);
    assert!(model.can_unpin, "charlie moderates Forked");
    let end = model.end.expect("no more pins: the end state");
    assert_eq!(end.0, "You've reached the end");
    assert_eq!(
        end.1,
        "Members with \"Pin messages\" can pin messages for everyone."
    );

    let mut dm = app_in(None, GROUP_DM);
    let mut page = fixture_pins();
    page.has_more = false;
    for pin in &mut page.items {
        pin.message.channel_id = GROUP_DM;
    }
    pins_open(&mut dm, GROUP_DM, page);
    let model = pins::model(&dm).expect("open");
    assert!(model.can_unpin, "anyone unpins in a DM");
    assert_eq!(
        model.end.expect("the end state").1,
        "Pin messages here for everyone to see."
    );

    // No pins at all: the empty state.
    let mut empty = app_in(None, GROUP_DM);
    pins_open(
        &mut empty,
        GROUP_DM,
        PinsPage {
            items: Vec::new(),
            has_more: false,
        },
    );
    let model = pins::model(&empty).expect("open");
    assert_eq!(
        model.body,
        pins::Body::Empty {
            heading: "No pinned messages",
            text: "Pinned messages show up here.",
        }
    );

    // Jump closes the popout; the X asks to unpin (the confirm is the store's).
    let actions = pins::update(
        pins::Message::Jump {
            channel_id: GENERAL,
            message_id: PINNED,
        },
        &app,
        &mut State::default(),
    );
    same(
        &actions,
        &[
            UserAction::ClosePins,
            UserAction::JumpToMessage {
                channel_id: GENERAL,
                message_id: PINNED,
            },
        ],
    );
    let actions = pins::update(
        pins::Message::Unpin {
            channel_id: GENERAL,
            message_id: PINNED,
        },
        &app,
        &mut State::default(),
    );
    same(
        &actions,
        &[UserAction::PinMessage {
            channel_id: GENERAL,
            message_id: PINNED,
            pin: false,
            confirmed: false,
        }],
    );
}

#[test]
fn pins_unpin_x_asks_the_popouts_own_confirm() {
    let mut app = app_in(Some(GUILD), GENERAL);
    pins_open(&mut app, GENERAL, fixture_pins());
    let unpin = pins::Message::Unpin {
        channel_id: GENERAL,
        message_id: PINNED,
    };

    // The X: "Unpin message" / "Send this pin back in time?" / "Unpin it", no Shift tip
    // (`ChannelPinsContent.tsx` `handleUnpin`).
    let mut state = State::default();
    let actions = pins::update(unpin.clone(), &app, &mut state);
    apply(&mut app, actions);
    let shown = confirm::model(&app, &state).expect("the unpin confirm");
    assert_eq!(
        (
            shown.title.as_str(),
            shown.body.as_str(),
            shown.primary.as_str()
        ),
        ("Unpin message", "Send this pin back in time?", "Unpin it")
    );
    assert!(!shown.shift_tip && shown.preview && !shown.danger);

    // Cancelled, the same message's menu item asks the message-action strings again.
    let actions = flaxative_ui::screens::main::message_actions::confirm::update(
        &mut state,
        confirm::Message::Cancel,
        &app,
    );
    apply(&mut app, actions);
    assert_eq!(state.pins_unpin, None);
    apply(
        &mut app,
        vec![UserAction::PinMessage {
            channel_id: GENERAL,
            message_id: PINNED,
            pin: false,
            confirmed: false,
        }],
    );
    let shown = confirm::model(&app, &state).expect("the menu's unpin confirm");
    assert_eq!(shown.body, "Unpin this message?");
    apply(&mut app, vec![UserAction::CloseConfirm]);

    // Shift held: unpinned at once.
    let mut state = State {
        shift: true,
        ..State::default()
    };
    same(
        &pins::update(unpin, &app, &mut state),
        &[UserAction::PinMessage {
            channel_id: GENERAL,
            message_id: PINNED,
            pin: false,
            confirmed: true,
        }],
    );
    assert_eq!(state.pins_unpin, None);
}

#[test]
fn inbox_tabs() {
    let mut app = app_in(Some(GUILD), GENERAL);
    assert!(inbox::model(&app).is_none(), "closed until opened");

    apply(&mut app, vec![UserAction::OpenInbox(InboxTab::Bookmarks)]);
    let model = inbox::model(&app).expect("open");
    assert_eq!(
        model
            .tabs
            .iter()
            .map(|tab| (tab.label, tab.selected))
            .collect::<Vec<_>>(),
        [("Bookmarks", true), ("Mentions", false)]
    );
    assert_eq!(model.body, inbox::Body::Loading);

    let saved: Vec<SavedMessage> = serde_json::from_str(SAVED).expect("saved_messages.json");
    app.apply(CoreEvent::Api(ApiResult::SavedMessages {
        id: app.chat.inbox.loading.expect("a request"),
        items: saved,
    }));
    let model = inbox::model(&app).expect("open");
    let inbox::Body::Cards {
        cards,
        end,
        loading_more,
    } = &model.body
    else {
        panic!("cards, not {:?}", model.body);
    };
    assert!(!loading_more);
    assert_eq!(cards.len(), 2);
    // The community's icon (or acronym) before the channel's name (#395).
    assert!(matches!(&cards[0].source, inbox::Source::Guild { name, .. } if name == "Forked"));
    assert!(cards[0].message.is_some());
    assert_eq!(cards[0].channel_label, "general");
    assert!(
        cards[1].message.is_none(),
        "a bookmark the user lost access to"
    );
    assert_eq!(
        *end,
        Some(("You've reached the end", "That's all of them."))
    );

    // Remove bookmark and Jump.
    let first = &cards[0];
    let actions = inbox::update(
        inbox::Message::RemoveBookmark {
            channel_id: first.channel_id,
            message_id: first.message_id,
        },
        &app,
    );
    same(
        &actions,
        &[UserAction::ToggleBookmark {
            channel_id: GENERAL,
            message_id: PINNED,
        }],
    );
    let actions = inbox::update(
        inbox::Message::Jump {
            channel_id: GENERAL,
            message_id: PINNED,
        },
        &app,
    );
    same(
        &actions,
        &[
            UserAction::CloseInbox,
            UserAction::JumpToMessage {
                channel_id: GENERAL,
                message_id: PINNED,
            },
        ],
    );

    // The Mentions tab.
    let actions = inbox::update(inbox::Message::Tab(InboxTab::Mentions), &app);
    same(&actions, &[UserAction::OpenInbox(InboxTab::Mentions)]);
    apply(&mut app, actions);
    let mentions: Vec<Message> = serde_json::from_str(MENTIONS).expect("mentions.json");
    app.apply(CoreEvent::Api(ApiResult::RecentMentions(mentions)));
    let model = inbox::model(&app).expect("open");
    assert_eq!(
        model
            .tabs
            .iter()
            .map(|tab| tab.selected)
            .collect::<Vec<_>>(),
        [false, true]
    );
    let inbox::Body::Cards { cards, end, .. } = &model.body else {
        panic!("cards, not {:?}", model.body);
    };
    assert_eq!(cards.len(), 1);
    // A mention's X is "Remove mention" (#395).
    assert!(cards[0].removable && cards[0].mention);
    same(
        &inbox::update(inbox::Message::RemoveMention(cards[0].message_id), &app),
        &[UserAction::RemoveRecentMention(cards[0].message_id)],
    );
    // One short page: the whole list, no next page when scrolled to its end.
    assert!(inbox::update(inbox::Message::Scrolled(true), &app).is_empty());
    assert_eq!(
        *end,
        Some((
            "You've reached the end",
            "You've seen all your recent mentions. More will appear here soon."
        ))
    );

    // An empty tab.
    let mut fresh = app_in(Some(GUILD), GENERAL);
    apply(&mut fresh, vec![UserAction::OpenInbox(InboxTab::Mentions)]);
    fresh.apply(CoreEvent::Api(ApiResult::RecentMentions(Vec::new())));
    assert_eq!(
        inbox::model(&fresh).expect("open").body,
        inbox::Body::Empty {
            heading: "No mentions yet",
            text: "Mentions of you show up here for 7 days.".to_owned(),
        }
    );

    let actions = inbox::update(inbox::Message::Close, &app);
    same(&actions, &[UserAction::CloseInbox]);
}

/// The pins and inbox popouts are resized from their bottom, left and bottom-left edges, no
/// smaller than their minimum; the size is written to this machine's settings when the drag
/// ends and read back next time (`useResizablePane`, `UI_*_POPOUT_SIZE`, #395).
#[test]
fn popouts_resize_and_keep_their_size() {
    use flaxative_core::settings::{LocalChange, Popout, SettingsAction};
    use flaxative_ui::screens::main::popout_resize::{self, Edge, Message};
    use iced::{Point, Size};
    let mut app = app_in(Some(GUILD), GENERAL);
    let mut state = popout_resize::State::default();
    assert_eq!(
        popout_resize::size(&state, &app, Popout::Pins),
        Size::new(pins::WIDTH, pins::HEIGHT)
    );
    assert_eq!(
        popout_resize::size(&state, &app, Popout::Inbox),
        Size::new(inbox::WIDTH, inbox::HEIGHT)
    );
    let from = Size::new(pins::WIDTH, pins::HEIGHT);
    let _ = popout_resize::update(
        &mut state,
        Message::Start {
            popout: Popout::Pins,
            edge: Edge::BottomLeft,
            size: from,
        },
    );
    assert!(popout_resize::dragging(&state));
    let _ = popout_resize::update(&mut state, Message::Move(Point::new(800.0, 300.0)));
    let _ = popout_resize::update(&mut state, Message::Move(Point::new(760.0, 350.0)));
    // Left and down grow it.
    assert_eq!(
        popout_resize::size(&state, &app, Popout::Pins),
        Size::new(520.0, 690.0)
    );
    let actions = popout_resize::update(&mut state, Message::End);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Settings(SettingsAction::Local(
                LocalChange::PopoutSize(Popout::Pins, 520, 690)
            ))]
        ),
        "{actions:?}"
    );
    assert!(!popout_resize::dragging(&state));
    // Never below the minimum.
    let _ = popout_resize::update(
        &mut state,
        Message::Start {
            popout: Popout::Inbox,
            edge: Edge::Left,
            size: Size::new(inbox::WIDTH, inbox::HEIGHT),
        },
    );
    let _ = popout_resize::update(&mut state, Message::Move(Point::new(100.0, 100.0)));
    let _ = popout_resize::update(&mut state, Message::Move(Point::new(900.0, 100.0)));
    assert_eq!(
        popout_resize::size(&state, &app, Popout::Inbox),
        Size::new(inbox::MIN_WIDTH, inbox::HEIGHT)
    );

    // The stored size is the next session's.
    let mut machine =
        flaxative_core::persist::LocalSettings::new(uuid::Uuid::nil(), "t".repeat(32))
            .split()
            .0;
    machine
        .chat_local
        .popout_sizes
        .set(Popout::Inbox, (700, 800));
    std::sync::Arc::make_mut(&mut app.machine).settings = Some(machine);
    assert_eq!(
        popout_resize::size(&popout_resize::State::default(), &app, Popout::Inbox),
        Size::new(700.0, 800.0)
    );
}

#[test]
fn favorites_returns_to_the_same_inbox_tab_without_losing_its_request() {
    let mut app = app_in(Some(GUILD), GENERAL);
    let tab = InboxTab::Bookmarks;
    apply(&mut app, vec![UserAction::OpenInbox(tab)]);
    let pending = app.chat.inbox.loading;
    let actions = inbox::update(inbox::Message::Favorites(Box::new(Action::Open)), &app);
    apply(&mut app, actions);
    let model = inbox::model(&app).expect("open library");
    assert!(matches!(model.body, inbox::Body::Favorites(_)));
    assert!(model.tabs.iter().all(|tab| !tab.selected));
    assert!(inbox::images(&app).is_empty());
    let actions = inbox::update(inbox::Message::Tab(tab), &app);
    apply(&mut app, actions);
    assert!(app.chat.inbox.favorites.view.is_none());
    assert_eq!(app.chat.inbox.loading, pending);
    assert!(inbox::model(&app).expect("bookmarks").tabs[0].selected);
}

/// Sends `action` through the inbox; the Favorites request it makes.
fn act(app: &mut App, action: Action) -> EffectId {
    let mut actions = inbox::update(inbox::Message::Favorites(Box::new(action)), app);
    let action = actions.pop().expect("one action");
    sent(app.apply(CoreEvent::User(action)))
}

fn reply(app: &mut App, id: EffectId, reply: Reply) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::Favorites {
        id,
        reply: Box::new(reply),
    }))
}

fn sent(effects: Vec<Effect>) -> EffectId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::Favorites(_),
            } => Some(*id),
            _ => None,
        })
        .expect("a Favorites request")
}

/// The Favorites library opened from the inbox, with no media in it.
fn library_open() -> App {
    let mut app = app_in(Some(GUILD), GENERAL);
    apply(&mut app, vec![UserAction::OpenInbox(InboxTab::Bookmarks)]);
    let check = act(&mut app, Action::Open);
    let list = sent(reply(&mut app, check, Reply::Ready(true)));
    let empty = serde_json::from_value(json!({"items":[],"next_cursor":null})).expect("page");
    reply(&mut app, list, Reply::Page(empty));
    app
}

/// The message library with one bookmark (900) of `PINNED`, and that item as the server sent it.
fn bookmark_open() -> (App, Value) {
    let mut app = library_open();
    let list = act(&mut app, Action::List(true));
    let item = json!({
        "id": "900",
        "kind": "message",
        "tags": [],
        "available": true,
        "source": {
            "type": "message",
            "guild_id": GUILD.to_string(),
            "channel_id": GENERAL.to_string(),
            "message_id": PINNED.to_string(),
        },
        "message": fixture_pins().items[0].message,
    });
    let page = json!({"items": [item], "next_cursor": null});
    let page = serde_json::from_value(page).expect("page");
    reply(&mut app, list, Reply::Page(page));
    (app, item)
}

/// A bookmark in the library jumps to its message, and its copy is there to draw only while
/// the original may be read.
#[test]
fn a_bookmark_in_favorites_jumps_and_loses_its_copy_when_hidden() {
    let (mut app, mut item) = bookmark_open();
    let listed = app.chat.inbox.favorites.item(Snowflake(900));
    let listed = listed.expect("the bookmark");
    assert!(copy(&app, listed).is_some());
    let source = listed.source.expect("a source");
    let jump = inbox::Message::Jump {
        channel_id: source.channel_id,
        message_id: source.message_id,
    };
    same(
        &inbox::update(jump, &app),
        &[
            UserAction::CloseInbox,
            UserAction::JumpToMessage {
                channel_id: GENERAL,
                message_id: PINNED,
            },
        ],
    );

    item["content_hidden"] = json!(true);
    let hidden = GatewayEvent::from_dispatch("FAVORITE_ITEM_UPDATE", json!({"item": item}));
    app.apply(CoreEvent::Gateway(hidden.expect("update")));
    let listed = app.chat.inbox.favorites.item(Snowflake(900));
    assert!(listed.expect("still listed").message.is_none());
}

#[test]
fn a_bookmark_in_favorites_is_unavailable_once_a_role_change_hides_its_channel() {
    let (mut app, _) = bookmark_open();
    let mut roles: Vec<_> = app.guilds.by_id[&GUILD].roles.values().cloned().collect();
    for role in &mut roles {
        role.permissions = role.permissions.difference(Permissions::VIEW_CHANNEL);
    }
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildRoleUpdateBulk {
        guild_id: GUILD,
        roles,
    }));
    let listed = app.chat.inbox.favorites.item(Snowflake(900));
    let listed = listed.expect("still listed");
    assert!(copy(&app, listed).is_none() && listed.message.is_none());
    assert!(!visible(listed), "drawn as an unavailable item");
}

#[test]
fn a_link_known_only_from_favorites_search_opens() {
    let mut app = library_open();
    apply(
        &mut app,
        vec![UserAction::Favorites(Box::new(Action::Filter(
            "word".into(),
        )))],
    );
    let search = act(&mut app, Action::Search);
    let link = |id: &str, status: &str| {
        json!({"id":id,"kind":"link","tags":[],"url":"https://example.invalid/found","status":status})
    };
    let page = json!({
        "items": [link("200", "ready"), link("201", "resolving")],
        "next_cursor": null,
        "partial": false,
        "scanned": 0,
    });
    let page = serde_json::from_value(page).expect("search page");
    reply(&mut app, search, Reply::Search(page));

    same(
        &inbox::update(inbox::Message::OpenFavorite(Snowflake(200)), &app),
        &[UserAction::OpenExternal {
            url: "https://example.invalid/found".to_owned(),
        }],
    );
    assert!(inbox::update(inbox::Message::OpenFavorite(Snowflake(201)), &app).is_empty());
}
