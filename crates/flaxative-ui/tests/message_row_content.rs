//! The parts of a message row that Text chat 24 adds (Text chat spec §3.5, §9.3): reply
//! previews, forwards, system messages, the mention and jump highlights, "(edited)", the
//! reactions row and the reactors modal. Models only: no renderer, so these run on Windows too.

use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::JumpTarget;
use flaxative_core::chat::reactions::ReactionModel;
use flaxative_core::selectors::{TimelineItem, timeline_with_offset};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, MessageRecord, UserAction};
use flaxative_ui::screens::main::messages;
use flaxative_ui::screens::main::modals::reactors;
use flaxative_ui::widgets::message_content::reactions;
use flaxative_ui::widgets::message_content::reply_preview::{self, ReplyPreview};
use flaxative_ui::widgets::message_content::{forward, system};
use flaxative_ui::widgets::message_row::{self, RowCtx};
use fluxer_proto::models::ReactionUsersPage;
use fluxer_proto::{GatewayEvent, Message, ReactionEmoji, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use time::UtcOffset;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const GROUP_DM: Snowflake = Snowflake(1_554_246_065_299_914_760);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);

/// The showcase messages of `textchat/history.json`.
const RELEASE: Snowflake = Snowflake(1_554_250_503_313_948_672);
const FORWARD: Snowflake = Snowflake(1_554_255_284_820_508_672);
const REPLY: Snowflake = Snowflake(1_554_255_536_478_748_672);
const REPLY_GONE: Snowflake = Snowflake(1_554_255_788_136_988_672);
const PIN: Snowflake = Snowflake(1_554_256_039_795_228_672);
const JOIN: Snowflake = Snowflake(1_554_256_291_453_468_672);
const REACTED: Snowflake = Snowflake(1_554_256_543_111_708_672);
const THREAD_CREATED: Snowflake = Snowflake(1_554_257_046_428_188_672);
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
const RECIPIENT_ADD: Snowflake = Snowflake(1_554_260_066_327_068_672);

/// `UserAction` has no `PartialEq`: compare what `Debug` prints.
fn same(actual: Vec<UserAction>, expected: Vec<UserAction>) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn user(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

fn history() -> Vec<Message> {
    let value: Value = serde_json::from_str(HISTORY).expect("the history fixture");
    serde_json::from_value(value["messages"].clone()).expect("messages")
}

/// Logged in as charlie (a Moderator of "Forked") with `channel` open and the showcase
/// messages of that channel loaded.
fn app_in(guild: Option<Snowflake>, channel: Snowflake, extra: Vec<Message>) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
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
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    user(&mut app, UserAction::SelectGuild(guild));
    user(&mut app, UserAction::SelectChannel(channel));
    let mut items: Vec<Message> = history()
        .into_iter()
        .filter(|message| message.channel_id == channel)
        .chain(extra)
        .collect();
    items.sort_by_key(|message| message.id);
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before: None,
        items: items.into_iter().rev().collect(),
    }));
    app
}

fn general() -> App {
    app_in(Some(GUILD), GENERAL, Vec::new())
}

fn record(app: &App, channel: Snowflake, id: Snowflake) -> &MessageRecord {
    app.messages
        .by_channel
        .get(&channel)
        .and_then(|messages| messages.items.get(&id))
        .unwrap_or_else(|| panic!("message {id} in {channel}"))
}

fn ctx(app: &App, guild: Option<Snowflake>) -> RowCtx<'_> {
    static NONE: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    RowCtx {
        app,
        guild,
        utc_offset: UtcOffset::UTC,
        now_unix: 0,
        media: None,
        nodes: None,
        revealed_spoilers: &NONE,
        // No attachment revealed (Text chat 22); a test's one empty set.
        revealed_attachments: Box::leak(Box::default()),
        selection: flaxative_ui::widgets::text_selection::RowSelection::Off,
        poll: None,
    }
}

/// A message of `author` in #general, from JSON fields over a plain message.
fn message(id: u64, author: Snowflake, timestamp: &str, fields: Value) -> Message {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {"id": author.to_string(), "username": format!("user{author}"), "discriminator": "0000"},
        "type": 0,
        "content": "hello",
        "timestamp": timestamp,
    });
    if let (Some(base), Some(extra)) = (value.as_object_mut(), fields.as_object()) {
        for (key, field) in extra {
            base.insert(key.clone(), field.clone());
        }
    }
    serde_json::from_value(value).expect("a message")
}

#[test]
fn reply_preview_states() {
    let app = general();
    let guild = Some(GUILD);

    // The target is loaded: its author (pinged, so with "@"), avatar and text.
    let loaded = reply_preview::model(&app, &record(&app, GENERAL, REPLY).message, guild);
    let Some(ReplyPreview::Loaded(reply)) = loaded else {
        panic!("a loaded reply, got {loaded:?}");
    };
    assert_eq!(reply.author_id, ADA);
    assert!(reply.mention);
    assert_eq!(reply.name, "@ada");
    assert_eq!(reply.message_id, RELEASE);
    assert!(
        reply
            .content
            .as_deref()
            .is_some_and(|text| text.starts_with("Release checklist"))
    );

    // `referenced_message: null`: the target is gone.
    assert_eq!(
        reply_preview::model(&app, &record(&app, GENERAL, REPLY_GONE).message, guild),
        Some(ReplyPreview::Deleted)
    );
    assert_eq!(ReplyPreview::Deleted.text(), "Original message was deleted");

    // No `referenced_message` and the target not loaded: it failed to load.
    let unknown = message(
        1_554_262_000_000_000_000,
        GRACE,
        "2026-09-28T23:00:00Z",
        json!({
            "type": 19,
            "content": "hm",
            "message_reference": {"channel_id": GENERAL.to_string(), "message_id": "1554200000000000000", "type": 0},
        }),
    );
    let failed = reply_preview::model(&app, &unknown, guild);
    assert_eq!(
        failed,
        Some(ReplyPreview::Failed {
            channel_id: GENERAL,
            message_id: Snowflake(1_554_200_000_000_000_000),
        })
    );
    assert_eq!(
        failed.map(|reply| reply.text()),
        Some("Original message failed to load".to_owned())
    );

    // A target without text: "Message contains attached media"; without a ping, no "@".
    let media_only = message(
        1_554_262_000_000_000_001,
        GRACE,
        "2026-09-28T23:01:00Z",
        json!({
            "type": 19,
            "message_reference": {"channel_id": GENERAL.to_string(), "message_id": FORWARD.to_string(), "type": 0},
        }),
    );
    let Some(ReplyPreview::Loaded(reply)) = reply_preview::model(&app, &media_only, guild) else {
        panic!("a loaded reply");
    };
    assert!(!reply.mention);
    assert!(!reply.name.starts_with('@'));
    assert_eq!(reply.content, None);
    assert_eq!(
        ReplyPreview::Loaded(reply).text(),
        "Message contains attached media"
    );

    // A forward or a plain message has no reply preview.
    for id in [FORWARD, RELEASE, PIN] {
        assert_eq!(
            reply_preview::model(&app, &record(&app, GENERAL, id).message, guild),
            None,
            "{id}"
        );
    }
}

#[test]
fn reply_click_jumps() {
    let app = general();
    let mut state = messages::State::default();
    state.sync(&app);
    let actions = messages::update(
        &mut state,
        messages::Message::Reply(reply_preview::Message::Jump {
            channel_id: GENERAL,
            message_id: RELEASE,
        }),
        &app,
    );
    same(
        actions,
        vec![UserAction::JumpToMessage {
            channel_id: GENERAL,
            message_id: RELEASE,
        }],
    );
    // The forward's "Forwarded from" jumps to the original too.
    let forward =
        forward::model(&app, &record(&app, GENERAL, FORWARD).message).expect("a forward model");
    assert_eq!(forward::FORWARDED_TEXT, "Forwarded");
    assert!(forward.content.starts_with("Release checklist"));
    assert_eq!(forward.attachments, 1);
    assert_eq!(forward.embeds, 1);
    assert_eq!(forward.stickers, 1);
    let source = forward.source.expect("the source channel is known");
    assert_eq!(source.channel, "general");
    assert_eq!(source.guild.as_deref(), Some("Forked"));
    same(
        messages::update(
            &mut state,
            messages::Message::Forward(forward::Message::Jump {
                channel_id: source.channel_id,
                message_id: source.message_id,
            }),
            &app,
        ),
        vec![UserAction::JumpToMessage {
            channel_id: GENERAL,
            message_id: RELEASE,
        }],
    );
}

/// The text of the system message `id` in `channel`.
fn system_text(app: &App, channel: Snowflake, guild: Option<Snowflake>, id: Snowflake) -> String {
    system::model(app, &record(app, channel, id).message, guild)
        .unwrap_or_else(|| panic!("a system message: {id}"))
        .text()
}

#[test]
fn system_message_strings_table() {
    let app = general();
    let guild = Some(GUILD);
    assert_eq!(
        system_text(&app, GENERAL, guild, PIN),
        "Charlie pinned a message to this channel. See all pinned messages."
    );
    assert_eq!(
        system_text(&app, GENERAL, guild, THREAD_CREATED),
        "ada started a thread Release checklist. See all threads"
    );

    // The links of the pin message: the pinned message, then the pins.
    let pin = system::model(&app, &record(&app, GENERAL, PIN).message, guild).expect("pin");
    assert_eq!(pin.icon, system::SystemIcon::Pin);
    let links: Vec<&system::Link> = pin
        .parts
        .iter()
        .filter_map(|part| match part {
            system::Part::Link { link, .. } => Some(link),
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        vec![
            &system::Link::JumpToMessage {
                channel_id: GENERAL,
                message_id: RELEASE,
            },
            &system::Link::OpenPins(GENERAL),
        ]
    );
    let mut state = messages::State::default();
    state.sync(&app);
    same(
        messages::update(
            &mut state,
            messages::Message::System(system::Message::Link(system::Link::OpenPins(GENERAL))),
            &app,
        ),
        vec![UserAction::OpenPins(GENERAL)],
    );

    // A thread system message and the thread starter.
    assert_eq!(
        system::model(&app, &record(&app, GENERAL, THREAD).message, guild),
        None,
        "a plain message is not a system message"
    );

    // Each type, from synthetic messages of grace in #general.
    let cases: [(u16, Value, &str); 9] = [
        (
            4,
            json!({"content": "release-talk"}),
            "Grace H. changed the channel name to release-talk.",
        ),
        (
            4,
            json!({"content": ""}),
            "Grace H. changed the channel name.",
        ),
        (5, json!({}), "Grace H. changed the channel icon."),
        (3, json!({}), "Grace H. started a call."),
        (
            1,
            json!({"mentions": [{"id": ADA.to_string(), "username": "ada", "discriminator": "0000"}]}),
            "Grace H. added ada to the group.",
        ),
        (
            1,
            json!({"mentions": []}),
            "Grace H. added someone to the group.",
        ),
        (
            2,
            json!({"mentions": [{"id": GRACE.to_string(), "username": "grace", "discriminator": "0000"}]}),
            "Grace H. has left the group.",
        ),
        (
            2,
            json!({"mentions": [{"id": ADA.to_string(), "username": "ada", "discriminator": "0000"}]}),
            "Grace H. removed ada from the group.",
        ),
        (
            12,
            json!({"content": "Fluxer News #announcements"}),
            "Grace H. followed Fluxer News #announcements into this channel. Messages published there will appear here.",
        ),
    ];
    let messages: Vec<Message> = cases
        .iter()
        .enumerate()
        .map(|(n, (kind, fields, _))| {
            let mut fields = fields.clone();
            fields["type"] = json!(kind);
            fields["author"] = json!({"id": GRACE.to_string(), "username": "grace", "discriminator": "0000", "global_name": "Grace H."});
            message(1_554_262_100_000_000_000 + n as u64, GRACE, "2026-09-28T23:10:00Z", fields)
        })
        .collect();
    let app = app_in(Some(GUILD), GENERAL, messages.clone());
    for (message, (_, _, expected)) in messages.iter().zip(cases) {
        assert_eq!(system_text(&app, GENERAL, guild, message.id), expected);
    }

    // The group DM's recipient add, with the added user from the store.
    let dm = app_in(None, GROUP_DM, Vec::new());
    assert_eq!(
        system_text(&dm, GROUP_DM, None, RECIPIENT_ADD),
        "Charlie added Grace H. to the group."
    );

    // Not drawn by the system row: plain, reply and the thread starter (Text chat 44).
    for kind in [0u16, 19, 21] {
        let plain = message(
            1_554_262_200_000_000_000,
            GRACE,
            "2026-09-28T23:20:00Z",
            json!({"type": kind}),
        );
        assert_eq!(system::model(&app, &plain, guild), None, "type {kind}");
    }
}

#[test]
fn call_durations_read_as_the_original() {
    for (seconds, expected) in [
        (0, "a few seconds"),
        (59, "a few seconds"),
        (60, "a minute"),
        (61, "2 minutes"),
        (12 * 60, "12 minutes"),
        (3_600, "1 hour"),
        (3_660, "1 hour and a minute"),
        (3_700, "1 hour and 2 minutes"),
        (2 * 86_400, "2 days"),
        (90_060, "1 day, 1 hour, and a minute"),
        (8 * 86_400, "1 week and 1 day"),
        (31_536_000, "1 year"),
    ] {
        assert_eq!(system::call_duration(seconds), expected, "{seconds} s");
    }
}

/// Call messages with their `call` (#375): ended, they say how long the call lasted, to whom
/// missed it "You missed a call from ..." with the flipped muted icon; going on, "Join the
/// call" while the call can be joined, which joins it.
#[test]
fn call_messages_say_how_long_and_who_missed_them() {
    let call_message = |n: u64, author: Snowflake, call: Value| {
        let name = if author == CHARLIE {
            "charlie"
        } else {
            "grace"
        };
        message(
            1_554_262_300_000_000_000 + n,
            author,
            "2026-09-28T23:10:00Z",
            json!({
                "type": 3,
                "content": "",
                "channel_id": GROUP_DM.to_string(),
                "author": {"id": author.to_string(), "username": name, "discriminator": "0000", "global_name": if author == CHARLIE { "Charlie" } else { "Grace H." }},
                "call": call,
            }),
        )
    };
    let ended = "2026-09-28T23:22:00Z";
    let messages = vec![
        call_message(
            1,
            GRACE,
            json!({"participants": [GRACE.to_string(), CHARLIE.to_string()], "ended_timestamp": ended}),
        ),
        call_message(
            2,
            GRACE,
            json!({"participants": [GRACE.to_string()], "ended_timestamp": "2026-09-28T23:10:20Z"}),
        ),
        call_message(
            3,
            CHARLIE,
            json!({"participants": [CHARLIE.to_string()], "ended_timestamp": ended}),
        ),
        call_message(
            4,
            GRACE,
            json!({"participants": [GRACE.to_string()], "ended_timestamp": null}),
        ),
    ];
    let mut app = app_in(None, GROUP_DM, messages.clone());
    let model = |app: &App, n: usize| {
        system::model(app, &record(app, GROUP_DM, messages[n].id).message, None)
            .expect("a call message")
    };
    let was_in = model(&app, 0);
    assert_eq!(
        was_in.text(),
        "Grace H. started a call that lasted 12 minutes."
    );
    assert_eq!(was_in.icon, system::SystemIcon::Call);
    let missed = model(&app, 1);
    assert_eq!(
        missed.text(),
        "You missed a call from Grace H. that lasted a few seconds."
    );
    assert_eq!(missed.icon, system::SystemIcon::MissedCall);
    let own = model(&app, 2);
    assert_eq!(own.text(), "Charlie started a call that lasted 12 minutes.");
    assert_eq!(own.icon, system::SystemIcon::Call);

    // Going on, but the client knows no call there: nothing to join.
    assert_eq!(model(&app, 3).text(), "Grace H. started a call.");
    // grace is in the call: "Join the call" joins it.
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "CALL_CREATE",
            json!({
                "channel_id": GROUP_DM.to_string(),
                "ringing": [],
                "voice_states": [{"user_id": GRACE.to_string(), "channel_id": GROUP_DM.to_string()}],
            }),
        )
        .expect("a call"),
    ));
    let going_on = model(&app, 3);
    assert_eq!(going_on.text(), "Grace H. started a call. Join the call");
    assert_eq!(going_on.icon, system::SystemIcon::Call);
    assert!(going_on.parts.contains(&system::Part::Link {
        label: system::JOIN_THE_CALL.to_owned(),
        link: system::Link::JoinCall(GROUP_DM),
    }));
    let mut state = messages::State::default();
    state.sync(&app);
    same(
        messages::update(
            &mut state,
            messages::Message::System(system::Message::Link(system::Link::JoinCall(GROUP_DM))),
            &app,
        ),
        vec![UserAction::AcceptCall(GROUP_DM)],
    );
}

#[test]
fn join_message_rotation() {
    let app = general();
    // `SystemMessageUtils.getGuildJoinMessage`: the snowflake's timestamp modulo the 17 strings.
    assert_eq!(system::JOIN_MESSAGES.len(), 17);
    let join = &record(&app, GENERAL, JOIN).message;
    let index = usize::try_from(JOIN.timestamp_millis() % 17).expect("an index");
    assert_eq!(system::join_message_index(JOIN), index);
    assert_eq!(
        system_text(&app, GENERAL, Some(GUILD), JOIN),
        system::JOIN_MESSAGES[index].replace("{username}", "Linus")
    );
    assert_eq!(
        system::model(&app, join, Some(GUILD)).map(|model| model.icon),
        Some(system::SystemIcon::Join)
    );
    // Ids a millisecond apart walk through the list.
    let base = Snowflake(JOIN.0 - (JOIN.0 & ((1 << 22) - 1)));
    let indices: Vec<usize> = (0..17u64)
        .map(|ms| system::join_message_index(Snowflake(base.0 + (ms << 22))))
        .collect();
    let mut sorted = indices.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..17).collect::<Vec<_>>());
    assert_eq!(
        system::JOIN_MESSAGES[0].replace("{username}", "x"),
        "Glad you're here, x!"
    );
    assert_eq!(
        system::JOIN_MESSAGES[16].replace("{username}", "x"),
        "You've arrived, x! Let's get started."
    );
}

#[test]
fn mention_highlight_when_mentioned_or_role() {
    let extra = vec![
        message(
            1_554_262_300_000_000_000,
            ADA,
            "2026-09-28T23:30:00Z",
            json!({"mention_roles": [MODERATORS.to_string()]}),
        ),
        message(
            1_554_262_300_000_000_001,
            ADA,
            "2026-09-28T23:31:00Z",
            json!({"mention_roles": ["1554245914976059999"]}),
        ),
        message(
            1_554_262_300_000_000_002,
            ADA,
            "2026-09-28T23:32:00Z",
            json!({"mention_everyone": true}),
        ),
    ];
    let mut app = app_in(Some(GUILD), GENERAL, extra);
    let ctx_guild = Some(GUILD);
    let row = |app: &App, id: Snowflake| {
        message_row::model(record(app, GENERAL, id), false, &ctx(app, ctx_guild))
    };
    // charlie is mentioned in the release message, by role, by @everyone; not in others.
    assert!(row(&app, RELEASE).mentioned);
    assert!(row(&app, Snowflake(1_554_262_300_000_000_000)).mentioned);
    assert!(!row(&app, Snowflake(1_554_262_300_000_000_001)).mentioned);
    assert!(row(&app, Snowflake(1_554_262_300_000_000_002)).mentioned);
    assert!(!row(&app, REACTED).mentioned);
    assert!(!row(&app, REACTED).highlighted);

    // A jump highlights its target until its timer ends.
    app.chat.nav.jump = Some(JumpTarget {
        channel_id: GENERAL,
        message_id: REACTED,
        highlight: None,
    });
    assert!(row(&app, REACTED).highlighted);
    assert!(!row(&app, RELEASE).highlighted);
    assert_eq!(
        message_row::MENTION_BAR,
        iced::Color::from_rgb8(234, 197, 50)
    );

    // "(edited)": the full date of the edit in the tooltip, after 750 ms.
    assert_eq!(
        message_row::EDITED_TOOLTIP_DELAY,
        std::time::Duration::from_millis(750)
    );
    let edited = message(
        1_554_262_300_000_000_003,
        ADA,
        "2026-09-28T23:33:00Z",
        json!({"edited_timestamp": "2026-09-28T23:40:00Z"}),
    );
    let app = app_in(Some(GUILD), GENERAL, vec![edited]);
    let model = row(&app, Snowflake(1_554_262_300_000_000_003));
    assert!(model.edited);
    assert_eq!(
        model.edited_date.as_deref(),
        Some("28 September 2026 11:40 PM")
    );
}

fn unicode(name: &str) -> ReactionEmoji {
    ReactionEmoji {
        id: None,
        name: name.to_owned(),
        animated: false,
    }
}

#[test]
fn reaction_pill_mine_style_and_click() {
    let app = general();
    let models = flaxative_core::chat::reactions::reactions(&app, GENERAL, REACTED);
    assert_eq!(models.len(), 4);
    assert!(models[0].me);
    assert!(!models[1].me);

    let colors = flaxative_ui::theme::Theme::DARK.colors();
    let mine = reactions::pill_style(colors, true, false);
    assert_eq!(mine.background, colors.brand_tint);
    assert_eq!(mine.border, colors.brand_tint_border);
    assert_eq!(mine.text, colors.text_on_brand_tint);
    let other = reactions::pill_style(colors, false, false);
    assert_eq!(other.background, colors.background_secondary);
    assert_eq!(other.border, iced::Color::TRANSPARENT);
    assert_eq!(other.text, colors.text_tertiary);
    let hovered = reactions::pill_style(colors, false, true);
    assert_eq!(hovered.background, colors.background_modifier_hover);
    assert_eq!(hovered.border, colors.background_modifier_accent);
    assert_eq!(
        reactions::pill_style(colors, true, true).background,
        colors.brand_tint_hover
    );

    // A click toggles the reaction through the store.
    let mut state = messages::State::default();
    state.sync(&app);
    let click = messages::update(
        &mut state,
        messages::Message::Reactions {
            message: REACTED,
            event: reactions::Message::Toggle(unicode("🎉")),
        },
        &app,
    );
    same(
        click,
        vec![UserAction::ToggleReaction {
            channel_id: GENERAL,
            message_id: REACTED,
            emoji: unicode("🎉"),
        }],
    );

    // `render_reactions` off hides the row.
    assert!(reactions::visible(&app));
    let mut hidden = general();
    let settings = json!({"render_reactions": false});
    hidden.session.user_settings = Some(serde_json::from_value(settings).expect("settings"));
    assert!(!reactions::visible(&hidden));
}

/// Opening a pill's tooltip asks the store for its first reactors
/// (`ReactionTooltip.tsx:69-89`); the store asks the server for three, once.
#[test]
fn reaction_tooltip_open_asks_for_the_first_reactors() {
    let mut app = general();
    let mut state = messages::State::default();
    state.sync(&app);
    let actions = messages::update(
        &mut state,
        messages::Message::Reactions {
            message: REACTED,
            event: reactions::Message::TooltipOpened(unicode("🎉")),
        },
        &app,
    );
    same(
        actions.clone(),
        vec![UserAction::OpenReactionTooltip {
            channel_id: GENERAL,
            message_id: REACTED,
            emoji: unicode("🎉"),
        }],
    );
    for action in actions {
        let effects = app.apply(CoreEvent::User(action));
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                flaxative_core::Effect::Api {
                    req: flaxative_core::ApiRequest::FetchReactionUsers {
                        limit: 3,
                        after: None,
                        ..
                    },
                    ..
                }
            )),
            "{effects:?}"
        );
    }
    let model = &flaxative_core::chat::reactions::reactions(&app, GENERAL, REACTED)[0];
    assert!(model.tooltip_loading);
    // A hover is the media state's, not the store's.
    assert!(
        messages::update(
            &mut state,
            messages::Message::Reactions {
                message: REACTED,
                event: reactions::Message::Hover {
                    emoji: unicode("🎉"),
                    hovering: true,
                },
            },
            &app,
        )
        .is_empty()
    );
}

#[test]
fn reaction_tooltip_text_format() {
    let model = |names: &[&str], count: u32, emoji: EmojiRef| ReactionModel {
        emoji,
        count,
        me: false,
        tooltip_names: names.iter().map(|name| (*name).to_owned()).collect(),
        tooltip_loading: false,
    };
    let tada = || EmojiRef::Unicode("🎉".to_owned());
    let blob = || EmojiRef::Custom {
        id: Snowflake(1),
        name: "blobwave".to_owned(),
        animated: false,
    };
    assert_eq!(
        reactions::TOOLTIP_DELAY,
        std::time::Duration::from_millis(500)
    );
    assert_eq!(reactions::CLICK_TO_VIEW_ALL, "Click to view all reactions");
    assert_eq!(
        reactions::tooltip_text(&model(&["ada"], 1, tada())),
        ":tada: reacted by ada"
    );
    assert_eq!(
        reactions::tooltip_text(&model(&["ada", "grace"], 2, blob())),
        ":blobwave: reacted by ada and grace"
    );
    assert_eq!(
        reactions::tooltip_text(&model(&["ada", "grace", "linus"], 3, tada())),
        ":tada: reacted by ada, grace, and linus"
    );
    assert_eq!(
        reactions::tooltip_text(&model(&["ada", "grace", "linus"], 4, tada())),
        ":tada: reacted by ada, grace, linus, and 1 other"
    );
    assert_eq!(
        reactions::tooltip_text(&model(&["ada"], 6, tada())),
        ":tada: reacted by ada and 5 others"
    );
    // Before anyone is known, the emoji's name alone.
    assert_eq!(
        reactions::tooltip_text(&model(&[], 6, blob())),
        ":blobwave:"
    );
    // An emoji the dataset does not know keeps its characters.
    assert_eq!(
        reactions::emoji_name(&EmojiRef::Unicode("\u{e000}".to_owned())),
        "\u{e000}"
    );
}

#[test]
fn reactors_modal_lists_and_pages() {
    let mut app = general();
    let mut state = messages::State::default();
    state.sync(&app);
    assert!(!state.reactors_open());
    assert_eq!(reactors::model(&app), None);

    let open = messages::update(
        &mut state,
        messages::Message::Reactions {
            message: REACTED,
            event: reactions::Message::OpenReactors(unicode("🎉")),
        },
        &app,
    );
    same(
        open.clone(),
        vec![UserAction::OpenReactors {
            channel_id: GENERAL,
            message_id: REACTED,
            emoji: unicode("🎉"),
        }],
    );
    assert!(state.reactors_open());
    for action in open {
        user(&mut app, action);
    }
    let page: ReactionUsersPage = serde_json::from_value(json!({
        "items": [
            {"id": CHARLIE.to_string(), "username": "charlie", "discriminator": "0000", "global_name": "Charlie"},
            {"id": ADA.to_string(), "username": "ada", "discriminator": "0000", "global_name": "Ada L."},
        ],
        "has_more": true,
        "next_after": ADA.to_string(),
    }))
    .expect("a page");
    app.apply(CoreEvent::Api(ApiResult::ReactionUsers {
        channel_id: GENERAL,
        message_id: REACTED,
        emoji: unicode("🎉"),
        after: None,
        limit: 100,
        page,
    }));

    let model = reactors::model(&app).expect("the modal");
    assert_eq!(reactors::WIDTH, 580.0);
    assert_eq!(reactors::HEIGHT, 440.0);
    // One tab per emoji of the message, the opened one selected.
    assert_eq!(model.tabs.len(), 4);
    assert!(model.tabs[0].selected);
    assert_eq!(model.tabs[0].count, 3);
    assert!(model.tabs[1..].iter().all(|tab| !tab.selected));
    // The reactors, with their guild name and tag; a moderator may remove anyone's.
    let names: Vec<&str> = model.rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["Charlie", "ada"]);
    assert_eq!(model.rows[1].tag, "ada");
    assert!(model.rows.iter().all(|row| row.removable));
    assert!(model.has_more);
    assert!(!model.loading);

    // Scrolling past 80 % asks for the next page; less does not.
    same(
        messages::update(
            &mut state,
            messages::Message::Reactors(reactors::Message::Scrolled(0.5)),
            &app,
        ),
        Vec::<UserAction>::new(),
    );
    same(
        messages::update(
            &mut state,
            messages::Message::Reactors(reactors::Message::Scrolled(0.9)),
            &app,
        ),
        vec![UserAction::LoadMoreReactors],
    );
    // Another tab loads that emoji's reactors.
    let blob = ReactionEmoji {
        id: Some(Snowflake(1_554_247_000_000_000_001)),
        name: "blobwave".to_owned(),
        animated: false,
    };
    same(
        messages::update(
            &mut state,
            messages::Message::Reactors(reactors::Message::Select(blob.clone())),
            &app,
        ),
        vec![UserAction::OpenReactors {
            channel_id: GENERAL,
            message_id: REACTED,
            emoji: blob,
        }],
    );
    // "Remove reaction": the user's own without an id, someone else's with theirs.
    same(
        messages::update(
            &mut state,
            messages::Message::Reactors(reactors::Message::Remove(CHARLIE)),
            &app,
        ),
        vec![UserAction::RemoveReaction {
            channel_id: GENERAL,
            message_id: REACTED,
            emoji: unicode("🎉"),
            user_id: None,
        }],
    );
    same(
        messages::update(
            &mut state,
            messages::Message::Reactors(reactors::Message::Remove(ADA)),
            &app,
        ),
        vec![UserAction::RemoveReaction {
            channel_id: GENERAL,
            message_id: REACTED,
            emoji: unicode("🎉"),
            user_id: Some(ADA),
        }],
    );
    // Closing hides it.
    messages::update(
        &mut state,
        messages::Message::Reactors(reactors::Message::Close),
        &app,
    );
    assert!(!state.reactors_open());
}

#[test]
fn grouping_reply_starts_group() {
    let grouped = |messages: Vec<Message>| -> Vec<bool> {
        let app = app_in(Some(GUILD), GENERAL, messages);
        let ids: Vec<Snowflake> = (0..3)
            .map(|n| Snowflake(1_554_263_000_000_000_000 + n))
            .collect();
        timeline_with_offset(&app, GENERAL, UtcOffset::UTC)
            .into_iter()
            .filter_map(|item| match item {
                TimelineItem::Message {
                    record,
                    grouped_with_previous,
                    ..
                } if ids.contains(&record.message.id) => Some(grouped_with_previous),
                _ => None,
            })
            .collect()
    };
    let at = |n: u64, minute: u32, fields: Value| {
        message(
            1_554_263_000_000_000_000 + n,
            ADA,
            &format!("2026-09-29T08:{minute:02}:00Z"),
            fields,
        )
    };
    // Same author a minute apart: grouped; a reply always starts a group, and the message
    // after it joins the reply's group.
    let reply = json!({
        "type": 19,
        "message_reference": {"channel_id": GENERAL.to_string(), "message_id": RELEASE.to_string(), "type": 0},
    });
    assert_eq!(
        grouped(vec![
            at(0, 0, json!({})),
            at(1, 1, reply),
            at(2, 2, json!({}))
        ]),
        [false, false, true]
    );
    // Turning notifications off starts a group; turning them back on does only with a mention.
    let silent = json!({"flags": 4096});
    assert_eq!(
        grouped(vec![
            at(0, 0, json!({})),
            at(1, 1, silent.clone()),
            at(2, 2, json!({}))
        ]),
        [false, false, true]
    );
    assert_eq!(
        grouped(vec![
            at(0, 0, json!({})),
            at(1, 1, silent),
            at(
                2,
                2,
                json!({"mentions": [{"id": GRACE.to_string(), "username": "grace", "discriminator": "0000"}]})
            )
        ]),
        [false, false, false]
    );
}
