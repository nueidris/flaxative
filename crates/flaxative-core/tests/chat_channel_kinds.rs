//! Channel types (Text chat plan, Task 38; spec §18.1, §18.2 table, §18.4 first three
//! bullets): what each channel type shows, the sidebar's icons and clicks, personal notes in
//! the DM list, the op 14 thread subscription, opening a thread the store does not know,
//! external links behind the warning, and the Phase 5 ports.

use flaxative_core::AccountLocal;
use flaxative_core::MachineSettings;
use flaxative_core::chat::channel_kinds::{ChannelView, view_of};
use flaxative_core::chat::links::LinkWarning;
use flaxative_core::chat::{
    ArchivedBefore, ArchivedKind, ForumAction, LocalChatSettings, ThreadOpenMode,
};
use flaxative_core::selectors::sidebar::{
    ChannelIcon, RowClick, dm_list, personal_notes, row_click, row_icon,
};
use flaxative_core::voice::{VoiceConnection, VoiceTarget};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, GatewayState,
    LocalSettings, PersistOp, PersistResult, UserAction,
};
use fluxer_proto::gateway::LazyRequest;
use fluxer_proto::{
    Channel, ChannelType, ForumLayout, ForumSortOrder, GatewayEvent, LoginResponse, Opcode,
    PermissionOverwrite, Permissions, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const CHANNEL_FORUM: &str = include_str!("../../../fixtures/rest/channel_forum.json");
const CHANNEL_MEDIA: &str = include_str!("../../../fixtures/rest/channel_media.json");
const CHANNEL_LINK: &str = include_str!("../../../fixtures/rest/channel_link.json");
const CHANNEL_NOTES: &str = include_str!("../../../fixtures/rest/channel_personal_notes.json");
const THREAD_PRIVATE: &str = include_str!("../../../fixtures/rest/thread_private.json");

/// The guild of the `READY` fixture that has the `threads` key; the user owns it.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The `READY` guild without the key.
const OTHER_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_393);
const CATEGORY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const VOICE: Snowflake = Snowflake(1_554_245_927_860_961_280);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const THREAD: Snowflake = Snowflake(1_554_260_000_000_000_010);
const UNKNOWN_THREAD: Snowflake = Snowflake(1_554_260_000_000_000_077);

fn ready_d() -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    frame["d"].clone()
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("typed dispatch"))
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn local_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

/// Logged in (after loading `settings`, when given) and `READY` received.
fn app_with(settings: Option<LocalSettings>, ready: Value) -> App {
    let well_known = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    app_on(well_known, settings, ready)
}

/// As [`app_with`], on the instance `well_known` describes.
fn app_on(well_known: WellKnown, settings: Option<LocalSettings>, ready: Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    if let Some(settings) = settings {
        app.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings,
            cached_ready: None,
        }));
    }
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(gateway("READY", ready));
    app
}

fn app() -> App {
    app_with(None, ready_d())
}

fn fixture_channel(json: &str) -> Channel {
    serde_json::from_str(json).expect("channel fixture")
}

/// A channel of `GUILD` of this type, named after it.
fn guild_channel(id: u64, kind: u16) -> Channel {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "guild_id": GUILD.to_string(),
        "type": kind,
        "name": format!("type-{kind}"),
        "position": 0,
        "parent_id": null,
        "permission_overwrites": []
    }))
    .expect("channel")
}

fn thread(id: Snowflake, parent: Snowflake, joined: bool) -> Value {
    let mut thread = json!({
        "id": id.to_string(),
        "type": 11,
        "guild_id": GUILD.to_string(),
        "parent_id": parent.to_string(),
        "owner_id": ADA.to_string(),
        "name": "A thread",
        "last_message_id": null,
        "rate_limit_per_user": 0,
        "flags": 0,
        "thread_metadata": {
            "archived": false,
            "auto_archive_duration": 4320,
            "archive_timestamp": "2026-11-12T09:35:00.000Z",
            "locked": false,
            "create_timestamp": "2026-11-12T09:35:00.000Z"
        },
        "message_count": 2,
        "total_message_sent": 2,
        "member_count": 1
    });
    if joined {
        thread["member"] = json!({
            "id": id.to_string(),
            "user_id": ME.to_string(),
            "join_timestamp": "2026-11-12T09:40:00.000Z",
            "flags": 0
        });
    }
    thread
}

fn typed_channel(value: Value) -> Channel {
    serde_json::from_value(value).expect("channel")
}

fn api_requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

fn fetch_channel_id(effects: &[Effect]) -> Option<(flaxative_core::EffectId, Snowflake)> {
    effects.iter().find_map(|effect| match effect {
        Effect::Api {
            id,
            req: ApiRequest::FetchChannel { id: channel },
        } => Some((*id, *channel)),
        _ => None,
    })
}

fn fetched_messages_of(effects: &[Effect]) -> Vec<Snowflake> {
    api_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::FetchMessages { channel_id, .. } => Some(*channel_id),
            _ => None,
        })
        .collect()
}

/// The op 14 frames among `effects` that say something about threads, as `(guild,
/// threads, thread_member_lists)`.
fn thread_frames(effects: &[Effect]) -> Vec<(Snowflake, Option<bool>, Option<Vec<Snowflake>>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(frame) if frame.op == Opcode::LazyRequest => {
                let request: LazyRequest =
                    serde_json::from_value(frame.d.clone().expect("d")).expect("a lazy request");
                Some(request)
            }
            _ => None,
        })
        .flat_map(|request| request.subscriptions.into_iter())
        .filter(|(_, subscription)| {
            subscription.threads.is_some() || subscription.thread_member_lists.is_some()
        })
        .map(|(guild, subscription)| {
            (
                guild,
                subscription.threads,
                subscription.thread_member_lists,
            )
        })
        .collect()
}

fn saved_settings(effects: &[Effect]) -> Vec<AccountLocal> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveAccountLocal(settings)) => {
                Some(settings.as_ref().clone())
            }
            _ => None,
        })
        .collect()
}

fn saved_machine(effects: &[Effect]) -> Vec<MachineSettings> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => {
                Some(settings.as_ref().clone())
            }
            _ => None,
        })
        .collect()
}

fn opened_urls(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::OpenUrl(url) => Some(url.to_string()),
            _ => None,
        })
        .collect()
}

/// Makes the user an ordinary member of `GUILD` (the fixture makes them its owner).
fn not_owner(app: &mut App) {
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    record.guild.owner_id = ADA;
}

fn everyone_denies(channel: &mut Channel, deny: Permissions) {
    channel.permission_overwrites.push(PermissionOverwrite {
        id: GUILD,
        kind: 0,
        allow: Permissions::empty(),
        deny,
    });
}

#[test]
fn view_of_every_channel_type() {
    let cases = [
        (0, ChannelView::Messages),
        (1, ChannelView::Messages),
        (2, ChannelView::Messages),
        (3, ChannelView::Messages),
        (4, ChannelView::None),
        (5, ChannelView::Messages),
        (10, ChannelView::Messages),
        (11, ChannelView::Messages),
        (12, ChannelView::Messages),
        (15, ChannelView::Forum),
        (16, ChannelView::Media),
        (998, ChannelView::Link),
        (999, ChannelView::Messages),
        (77, ChannelView::None),
    ];
    for (kind, view) in cases {
        assert_eq!(view_of(&guild_channel(9, kind)), view, "type {kind}");
    }
    // The fixtures shaped like the server say the same.
    assert_eq!(view_of(&fixture_channel(CHANNEL_FORUM)), ChannelView::Forum);
    assert_eq!(view_of(&fixture_channel(CHANNEL_MEDIA)), ChannelView::Media);
    assert_eq!(view_of(&fixture_channel(CHANNEL_LINK)), ChannelView::Link);
    assert_eq!(
        view_of(&fixture_channel(CHANNEL_NOTES)),
        ChannelView::Messages
    );
}

#[test]
fn forum_media_link_fetch_no_messages() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    for (id, kind) in [(901, 15), (902, 16), (903, 998)] {
        let channel = guild_channel(id, kind);
        app.channels.by_id.insert(channel.id, channel);
    }
    for id in [901_u64, 902, 903, CATEGORY.0] {
        let effects = app.apply(user(UserAction::SelectChannel(Snowflake(id))));
        assert!(
            fetched_messages_of(&effects).is_empty(),
            "no messages for {id}"
        );
        assert!(
            fetch_channel_id(&effects).is_none(),
            "a known channel is not fetched"
        );
    }
    // A text channel still loads its messages.
    let effects = app.apply(user(UserAction::SelectChannel(TEXT)));
    assert_eq!(fetched_messages_of(&effects), vec![TEXT]);
}

#[test]
fn row_icon_table() {
    let mut app = app();
    // Owner: every permission, so only the overwrites and flags matter.
    let plain = |kind: u16| guild_channel(900 + u64::from(kind), kind);
    let mature = |kind: u16| {
        let mut channel = plain(kind);
        channel.nsfw = true;
        channel
    };
    let locked = |kind: u16| {
        let mut channel = plain(kind);
        let deny = if kind == 2 {
            Permissions::CONNECT
        } else {
            Permissions::VIEW_CHANNEL
        };
        everyone_denies(&mut channel, deny);
        channel
    };
    let table = [
        (
            0,
            ChannelIcon::Text,
            ChannelIcon::TextMature,
            ChannelIcon::TextLocked,
        ),
        (
            5,
            ChannelIcon::Announcement,
            ChannelIcon::AnnouncementMature,
            ChannelIcon::AnnouncementLocked,
        ),
        (
            2,
            ChannelIcon::Voice,
            ChannelIcon::VoiceMature,
            ChannelIcon::VoiceLocked,
        ),
        (
            998,
            ChannelIcon::Link,
            ChannelIcon::LinkMature,
            ChannelIcon::LinkLocked,
        ),
        // No mature forum icon.
        (
            15,
            ChannelIcon::Forum,
            ChannelIcon::Forum,
            ChannelIcon::ForumLocked,
        ),
        // Media, threads, notes and categories have no variants.
        (
            16,
            ChannelIcon::Media,
            ChannelIcon::Media,
            ChannelIcon::Media,
        ),
        (
            10,
            ChannelIcon::Thread,
            ChannelIcon::Thread,
            ChannelIcon::Thread,
        ),
        (
            11,
            ChannelIcon::Thread,
            ChannelIcon::Thread,
            ChannelIcon::Thread,
        ),
        (
            12,
            ChannelIcon::Thread,
            ChannelIcon::Thread,
            ChannelIcon::Thread,
        ),
        (
            999,
            ChannelIcon::Notes,
            ChannelIcon::Notes,
            ChannelIcon::Notes,
        ),
        (
            4,
            ChannelIcon::Category,
            ChannelIcon::Category,
            ChannelIcon::Category,
        ),
        // Unknown kinds draw as text.
        (77, ChannelIcon::Text, ChannelIcon::Text, ChannelIcon::Text),
    ];
    for (kind, plain_icon, mature_icon, locked_icon) in table {
        assert_eq!(row_icon(&app, &plain(kind)), plain_icon, "plain {kind}");
        assert_eq!(row_icon(&app, &mature(kind)), mature_icon, "mature {kind}");
        assert_eq!(row_icon(&app, &locked(kind)), locked_icon, "locked {kind}");
        // Mature wins over locked (a forum has no mature icon: it stays locked).
        let mut both = locked(kind);
        both.nsfw = true;
        let expected = if kind == 15 { locked_icon } else { mature_icon };
        assert_eq!(row_icon(&app, &both), expected, "mature+locked {kind}");
    }
    // A text channel's lock is VIEW_CHANNEL, not CONNECT.
    let mut text = plain(0);
    everyone_denies(&mut text, Permissions::CONNECT);
    assert_eq!(row_icon(&app, &text), ChannelIcon::Text);

    // Without CONNECT the voice channel shows "no connect" (mature still wins).
    not_owner(&mut app);
    let mut voice = app.channels.by_id[&VOICE].clone();
    everyone_denies(&mut voice, Permissions::CONNECT);
    assert_eq!(row_icon(&app, &voice), ChannelIcon::VoiceNoConnect);
    voice.nsfw = true;
    assert_eq!(row_icon(&app, &voice), ChannelIcon::VoiceMature);

    // In an end-to-end encrypted call: every connection in the channel is capable, the guild
    // has VOICE_E2EE, and this client is in it.
    let mut app = self::app();
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .features
        .push("VOICE_E2EE".to_owned());
    for (user_id, connection) in [(ME, "c1"), (ADA, "c2")] {
        app.apply(gateway(
            "VOICE_STATE_UPDATE",
            json!({
                "guild_id": GUILD.to_string(),
                "channel_id": VOICE.to_string(),
                "user_id": user_id.to_string(),
                "connection_id": connection,
                "e2ee_capable": true
            }),
        ));
    }
    let voice = app.channels.by_id[&VOICE].clone();
    assert_eq!(
        row_icon(&app, &voice),
        ChannelIcon::Voice,
        "not in the call"
    );
    app.voice.connection = VoiceConnection::Connected {
        target: VoiceTarget {
            guild_id: Some(GUILD),
            channel_id: VOICE,
        },
        connection_id: "c1".to_owned(),
        endpoint: "wss://livekit.example".to_owned(),
        since: fluxer_proto::Timestamp::UNIX_EPOCH,
    };
    assert_eq!(row_icon(&app, &voice), ChannelIcon::VoiceEncrypted);
    let mut mature_voice = voice.clone();
    mature_voice.nsfw = true;
    assert_eq!(
        row_icon(&app, &mature_voice),
        ChannelIcon::VoiceEncrypted,
        "encrypted comes before mature"
    );
    // One connection that cannot take part: not encrypted.
    app.apply(gateway(
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": GUILD.to_string(),
            "channel_id": VOICE.to_string(),
            "user_id": ADA.to_string(),
            "connection_id": "c3",
            "e2ee_capable": false
        }),
    ));
    assert_eq!(row_icon(&app, &voice), ChannelIcon::Voice);
}

#[test]
fn row_click_link_opens_url_voice_joins_category_toggles() {
    let mut app = app();
    let link = fixture_channel(CHANNEL_LINK);
    let url = link.url.clone().expect("the link fixture has a url");
    assert_eq!(row_click(&app, &link), RowClick::OpenLink(url));
    // A link channel without a usable URL is selected like any other.
    let mut empty = link.clone();
    empty.url = None;
    assert_eq!(row_click(&app, &empty), RowClick::Select);

    let voice = app.channels.by_id[&VOICE].clone();
    assert_eq!(row_click(&app, &voice), RowClick::JoinVoice);
    let category = app.channels.by_id[&CATEGORY].clone();
    assert_eq!(row_click(&app, &category), RowClick::ToggleCategory);
    for id in [TEXT, NEWS] {
        let channel = app.channels.by_id[&id].clone();
        assert_eq!(row_click(&app, &channel), RowClick::Select);
    }
    assert_eq!(
        row_click(&app, &fixture_channel(CHANNEL_FORUM)),
        RowClick::Select
    );

    // In the call already, or without CONNECT: the click selects the channel.
    app.voice.connection = VoiceConnection::Connected {
        target: VoiceTarget {
            guild_id: Some(GUILD),
            channel_id: VOICE,
        },
        connection_id: "c1".to_owned(),
        endpoint: "wss://livekit.example".to_owned(),
        since: fluxer_proto::Timestamp::UNIX_EPOCH,
    };
    assert_eq!(row_click(&app, &voice), RowClick::Select);
    app.voice.connection = VoiceConnection::Idle;
    not_owner(&mut app);
    let mut no_connect = voice;
    everyone_denies(&mut no_connect, Permissions::CONNECT);
    assert_eq!(row_click(&app, &no_connect), RowClick::Select);
}

#[test]
fn personal_notes_first_and_not_in_dm_list() {
    // A READY that lists only DMs: the row is there all the same.
    let app = app();
    let notes = personal_notes(&app).expect("the account's own notes channel");
    assert_eq!(notes.id, ME);
    assert_eq!(notes.r#type, ChannelType::DmPersonalNotes);
    assert!(dm_list(&app).iter().all(|channel| channel.id != ME));

    let mut ready = ready_d();
    let mut notes: Value = serde_json::from_str(CHANNEL_NOTES).expect("notes fixture");
    notes["id"] = json!(ME.to_string());
    ready["private_channels"]
        .as_array_mut()
        .expect("private channels")
        .push(notes);
    let app = app_with(None, ready);
    let notes = personal_notes(&app).expect("the notes channel");
    assert_eq!(notes.r#type, ChannelType::DmPersonalNotes);
    let listed: Vec<Snowflake> = dm_list(&app).iter().map(|channel| channel.id).collect();
    assert_eq!(listed, vec![DM]);
    assert!(!listed.contains(&notes.id));
    assert_eq!(row_icon(&app, &notes), ChannelIcon::Notes);
}

/// The discovery fixture with this `community.personal_notes_enabled`.
fn notes_policy(enabled: bool) -> WellKnown {
    let mut document: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    document["community"]["personal_notes_enabled"] = json!(enabled);
    serde_json::from_value(document).expect("discovery document")
}

/// The Personal Notes channel of `user_id`, as a server lists it.
fn notes_of(user_id: Snowflake) -> Value {
    let mut notes: Value = serde_json::from_str(CHANNEL_NOTES).expect("notes fixture");
    notes["id"] = json!(user_id.to_string());
    notes
}

#[test]
fn notes_the_server_never_listed_open_and_send() {
    let mut app = app();
    let effects = app.apply(user(UserAction::SelectChannel(ME)));
    assert_eq!(app.ui.selected_channel, Some(ME));
    assert_eq!(fetched_messages_of(&effects), vec![ME]);
    assert!(
        fetch_channel_id(&effects).is_none(),
        "the channel is known to the store"
    );

    app.ui.drafts.insert(ME, "remember the milk".to_owned());
    let effects = app.apply(user(UserAction::SendDraft(ME)));
    assert!(
        api_requests(&effects).iter().any(|req| matches!(
            req,
            ApiRequest::SendMessage { channel_id, content, .. }
                if *channel_id == ME && content == "remember the milk"
        )),
        "{effects:?}"
    );
}

#[test]
fn notes_follow_the_instance_policy() {
    let app = app_on(notes_policy(true), None, ready_d());
    assert!(personal_notes(&app).is_some());

    // Off: no row, also when READY lists the channel.
    let mut listed = ready_d();
    listed["private_channels"]
        .as_array_mut()
        .expect("private channels")
        .push(notes_of(ME));
    for ready in [ready_d(), listed] {
        let app = app_on(notes_policy(false), None, ready);
        assert_eq!(personal_notes(&app), None);
        let listed: Vec<Snowflake> = dm_list(&app).iter().map(|channel| channel.id).collect();
        assert_eq!(listed, vec![DM]);
    }
}

#[test]
fn cached_notes_leave_when_discovery_turns_them_off() {
    for enabled in [true, false] {
        let mut app = App::new(CoreConfig::new(
            Url::parse("https://fluxer.forked.io").expect("instance URL"),
        ));
        app.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: Some(SecretString::from("flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0")),
            settings: local_settings(),
            cached_ready: Some(Box::new(
                serde_json::from_value(ready_d()).expect("READY payload"),
            )),
        }));
        assert!(app.stale);
        assert!(personal_notes(&app).is_some(), "shown from the cache");
        app.apply(CoreEvent::Api(ApiResult::Discover(notes_policy(enabled))));
        assert_eq!(personal_notes(&app).is_some(), enabled);
    }
}

#[test]
fn notes_belong_to_the_account_that_is_logged_in() {
    let mut app = app();
    app.apply(user(UserAction::Logout));
    assert_eq!(personal_notes(&app), None);
    app.apply(gateway("CHANNEL_CREATE", notes_of(ME)));
    assert!(
        !app.channels.by_id.contains_key(&ME),
        "a late dispatch after the logout"
    );

    app.apply(user(UserAction::SubmitLogin {
        login: "ada@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let mut ready = ready_d();
    ready["user"]["id"] = json!(ADA.to_string());
    app.apply(gateway("READY", ready));
    app.apply(gateway("CHANNEL_CREATE", notes_of(ME)));
    let notes: Vec<Snowflake> = app
        .channels
        .by_id
        .values()
        .filter(|channel| channel.r#type == ChannelType::DmPersonalNotes)
        .map(|channel| channel.id)
        .collect();
    assert_eq!(notes, vec![ADA], "one row, the second account's own");
}

#[test]
fn notes_keep_what_the_server_said_across_a_reconnect() {
    let server = typed_channel(notes_of(ME));
    assert!(server.last_message_id.is_some());
    let mut ready = ready_d();
    ready["private_channels"]
        .as_array_mut()
        .expect("private channels")
        .push(notes_of(ME));
    let mut app = app_with(None, ready);
    assert_eq!(personal_notes(&app), Some(server.clone()));

    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    app.apply(gateway("READY", ready_d()));
    assert_eq!(personal_notes(&app), Some(server));
}

#[test]
fn notes_ignore_duplicate_and_malformed_channel_events() {
    let mut app = app();
    app.apply(gateway("CHANNEL_CREATE", notes_of(ME)));
    app.apply(gateway("CHANNEL_CREATE", notes_of(ME)));
    assert_eq!(
        app.channels
            .by_id
            .values()
            .filter(|channel| channel.r#type == ChannelType::DmPersonalNotes)
            .count(),
        1,
        "duplicate channel events are idempotent"
    );
    let mut invalid_update = notes_of(ME);
    invalid_update["guild_id"] = json!(GUILD.to_string());
    app.apply(gateway("CHANNEL_UPDATE", invalid_update.clone()));
    app.apply(gateway(
        "CHANNEL_UPDATE_BULK",
        json!({"channels": [invalid_update]}),
    ));
    assert!(
        personal_notes(&app).is_some_and(|channel| channel.guild_id.is_none()),
        "invalid updates cannot replace the account's canonical notes channel"
    );
}

#[test]
fn subscribes_threads_for_selected_enabled_guild() {
    let mut app = app();
    let effects = app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    assert_eq!(
        thread_frames(&effects),
        vec![(GUILD, Some(true), Some(vec![]))]
    );
    // Once per session and guild.
    let effects = app.apply(user(UserAction::SelectChannel(TEXT)));
    assert!(thread_frames(&effects).is_empty());
    // Away and back: the original sends it again; the other guild was not unsubscribed.
    let effects = app.apply(user(UserAction::SelectGuild(None)));
    assert!(thread_frames(&effects).is_empty());
    let effects = app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    assert_eq!(
        thread_frames(&effects),
        vec![(GUILD, Some(true), Some(vec![]))]
    );

    // The members popout of a thread: its member list rides along.
    app.apply(gateway("THREAD_CREATE", thread(THREAD, TEXT, true)));
    app.chat.threads.members_open = Some(THREAD);
    let effects = app.apply(user(UserAction::SelectChannel(TEXT)));
    assert_eq!(
        thread_frames(&effects),
        vec![(GUILD, Some(true), Some(vec![THREAD]))]
    );
}

#[test]
fn direct_dm_selection_clears_thread_member_subscription_immediately() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(gateway("THREAD_CREATE", thread(THREAD, TEXT, true)));
    app.chat.threads.members_open = Some(THREAD);
    let effects = app.apply(user(UserAction::SelectChannel(TEXT)));
    assert_eq!(thread_frames(&effects), vec![(GUILD, Some(true), Some(vec![THREAD]))]);
    let effects = app.apply(user(UserAction::SelectChannel(DM)));
    assert_eq!((app.ui.selected_guild, app.ui.selected_channel), (None, Some(DM)));
    assert_eq!(thread_frames(&effects), vec![(GUILD, None, Some(vec![]))]);
}

#[test]
fn resubscribes_after_ready() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    // The connection drops: nothing is sent until the new session is up.
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    let effects = app.apply(user(UserAction::SelectChannel(TEXT)));
    assert!(thread_frames(&effects).is_empty());
    let effects = app.apply(gateway("READY", ready_d()));
    assert_eq!(
        thread_frames(&effects),
        vec![(GUILD, Some(true), Some(vec![]))]
    );
    // And again after the next READY, without a disconnect in between.
    let effects = app.apply(gateway("READY", ready_d()));
    assert_eq!(
        thread_frames(&effects),
        vec![(GUILD, Some(true), Some(vec![]))]
    );
}

#[test]
fn unsubscribes_when_threads_key_disappears() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    let mut guild = ready_d()["guilds"][0].clone();
    guild
        .as_object_mut()
        .expect("guild object")
        .remove("threads");
    let effects = app.apply(gateway("GUILD_CREATE", guild.clone()));
    assert_eq!(
        thread_frames(&effects),
        vec![(GUILD, Some(false), Some(vec![]))]
    );
    // Only once.
    let effects = app.apply(gateway("GUILD_CREATE", guild.clone()));
    assert!(thread_frames(&effects).is_empty());
    // The key comes back: subscribed again.
    guild["threads"] = json!([]);
    let effects = app.apply(gateway("GUILD_CREATE", guild));
    assert_eq!(
        thread_frames(&effects),
        vec![(GUILD, Some(true), Some(vec![]))]
    );
}

#[test]
fn no_thread_subscription_for_disabled_guild() {
    let mut app = app();
    let effects = app.apply(user(UserAction::SelectGuild(Some(OTHER_GUILD))));
    assert!(thread_frames(&effects).is_empty());
    let effects = app.apply(gateway("READY", ready_d()));
    assert!(thread_frames(&effects).is_empty());
    // Nor for the DM list.
    let effects = app.apply(user(UserAction::SelectGuild(None)));
    assert!(thread_frames(&effects).is_empty());
}

#[test]
fn open_unknown_thread_fetches_then_opens_panel() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    let effects = app.apply(user(UserAction::OpenThread(UNKNOWN_THREAD)));
    assert_eq!(
        fetch_channel_id(&effects).map(|(_, id)| id),
        Some(UNKNOWN_THREAD)
    );
    assert!(fetched_messages_of(&effects).is_empty());
    assert_eq!(
        app.chat.threads.pending_open,
        Some((UNKNOWN_THREAD, ThreadOpenMode::Panel))
    );
    assert_eq!(app.chat.threads.open_panel, None);
    // Asked again while the fetch is on its way: no second fetch.
    let effects = app.apply(user(UserAction::OpenThread(UNKNOWN_THREAD)));
    assert!(fetch_channel_id(&effects).is_none());

    let effects = app.apply(CoreEvent::Api(ApiResult::Channel(Box::new(typed_channel(
        thread(UNKNOWN_THREAD, TEXT, false),
    )))));
    assert!(app.chat.threads.by_id.contains_key(&UNKNOWN_THREAD));
    assert!(app.channels.by_id.contains_key(&UNKNOWN_THREAD));
    assert_eq!(app.chat.threads.open_panel, Some(UNKNOWN_THREAD));
    assert_eq!(app.chat.threads.pending_open, None);
    assert_eq!(fetched_messages_of(&effects), vec![UNKNOWN_THREAD]);
    // The selection stays on the parent.
    assert_eq!(app.ui.selected_channel, Some(TEXT));
}

#[test]
fn open_full_unknown_thread_selects_it_and_loads_messages() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    // The private thread of the fixture, moved into the thread-enabled guild.
    let mut private = fixture_channel(THREAD_PRIVATE);
    private.guild_id = Some(GUILD);
    private.parent_id = Some(TEXT);
    let effects = app.apply(user(UserAction::OpenThreadFull(private.id)));
    assert_eq!(
        fetch_channel_id(&effects).map(|(_, id)| id),
        Some(private.id)
    );
    assert_eq!(
        app.chat.threads.pending_open,
        Some((private.id, ThreadOpenMode::Full))
    );

    let effects = app.apply(CoreEvent::Api(ApiResult::Channel(Box::new(
        private.clone(),
    ))));
    assert_eq!(app.ui.selected_channel, Some(private.id));
    assert_eq!(fetched_messages_of(&effects), vec![private.id]);
    assert!(app.chat.threads.by_id.contains_key(&private.id));
    assert_eq!(app.chat.threads.pending_open, None);

    // A known thread opens in full at once, closing its side panel.
    app.apply(gateway("THREAD_CREATE", thread(THREAD, TEXT, true)));
    app.apply(user(UserAction::OpenThread(THREAD)));
    assert_eq!(app.chat.threads.open_panel, Some(THREAD));
    let effects = app.apply(user(UserAction::OpenThreadFull(THREAD)));
    assert!(fetch_channel_id(&effects).is_none());
    assert_eq!(app.ui.selected_channel, Some(THREAD));
    assert_eq!(app.chat.threads.open_panel, None);

    // Selecting a thread nobody told the client about fetches it too.
    let other = Snowflake(1_554_260_000_000_000_088);
    let effects = app.apply(user(UserAction::SelectChannel(other)));
    assert_eq!(fetch_channel_id(&effects).map(|(_, id)| id), Some(other));
    assert_eq!(
        app.chat.threads.pending_open,
        Some((other, ThreadOpenMode::Full))
    );
}

#[test]
fn jump_to_message_in_unknown_thread_opens_it() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    let message = Snowflake(1_554_260_000_000_000_099);
    let effects = app.apply(user(UserAction::JumpToMessage {
        channel_id: UNKNOWN_THREAD,
        message_id: message,
    }));
    assert_eq!(
        fetch_channel_id(&effects).map(|(_, id)| id),
        Some(UNKNOWN_THREAD)
    );
    // The history around the message is on its way already.
    assert!(api_requests(&effects).iter().any(|req| matches!(
        req,
        ApiRequest::FetchMessages { channel_id, around: Some(around), .. }
            if *channel_id == UNKNOWN_THREAD && *around == message
    )));
    app.apply(CoreEvent::Api(ApiResult::Channel(Box::new(typed_channel(
        thread(UNKNOWN_THREAD, TEXT, false),
    )))));
    assert_eq!(app.ui.selected_channel, Some(UNKNOWN_THREAD));
    assert!(app.chat.threads.by_id.contains_key(&UNKNOWN_THREAD));
    // The jump is still the one to show.
    assert_eq!(
        app.chat
            .nav
            .jump
            .map(|jump| (jump.channel_id, jump.message_id)),
        Some((UNKNOWN_THREAD, message))
    );
    // A jump into a known channel fetches nothing more.
    let effects = app.apply(user(UserAction::JumpToMessage {
        channel_id: TEXT,
        message_id: message,
    }));
    assert!(fetch_channel_id(&effects).is_none());
}

#[test]
fn fetch_404_clears_pending_open() {
    let mut app = app();
    let effects = app.apply(user(UserAction::OpenThread(UNKNOWN_THREAD)));
    let (id, _) = fetch_channel_id(&effects).expect("a fetch");
    // Another request's failure changes nothing.
    app.apply(CoreEvent::EffectFailed {
        id: flaxative_core::EffectId(id.0 + 1000),
        error: CoreError::Network("down".to_owned()),
    });
    assert!(app.chat.threads.pending_open.is_some());
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 404,
            code: Some("UNKNOWN_CHANNEL".to_owned()),
            message: "Unknown channel".to_owned(),
        },
    });
    assert_eq!(app.chat.threads.pending_open, None);
    assert_eq!(app.chat.threads.open_panel, None);
    // A late answer for it opens nothing.
    app.apply(CoreEvent::Api(ApiResult::Channel(Box::new(typed_channel(
        thread(UNKNOWN_THREAD, TEXT, false),
    )))));
    assert_eq!(app.chat.threads.open_panel, None);
}

#[test]
fn known_thread_opens_without_fetch() {
    let mut app = app();
    app.apply(gateway("THREAD_CREATE", thread(THREAD, TEXT, true)));
    let effects = app.apply(user(UserAction::OpenThread(THREAD)));
    assert!(fetch_channel_id(&effects).is_none());
    assert_eq!(app.chat.threads.open_panel, Some(THREAD));
    assert_eq!(app.chat.threads.pending_open, None);
    assert_eq!(fetched_messages_of(&effects), vec![THREAD]);
    // Selecting it and jumping in it fetch no channel either.
    let effects = app.apply(user(UserAction::SelectChannel(THREAD)));
    assert!(fetch_channel_id(&effects).is_none());
}

#[test]
fn external_trusted_opens_untrusted_warns() {
    let mut app = app();
    // The instance's own hosts are trusted.
    let effects = app.apply(user(UserAction::OpenExternal {
        url: "https://fluxer.forked.io/channels/@me".to_owned(),
    }));
    assert_eq!(
        opened_urls(&effects),
        vec!["https://fluxer.forked.io/channels/@me".to_owned()]
    );
    assert_eq!(app.chat.link_warning, None);
    // So are the original's built-in ones.
    let effects = app.apply(user(UserAction::OpenExternal {
        url: "https://docs.fluxer.app/x".to_owned(),
    }));
    assert_eq!(opened_urls(&effects).len(), 1);

    let effects = app.apply(user(UserAction::OpenExternal {
        url: "https://Docs.Example.org./guide".to_owned(),
    }));
    assert!(opened_urls(&effects).is_empty());
    assert_eq!(
        app.chat.link_warning,
        Some(LinkWarning {
            url: "https://Docs.Example.org./guide".to_owned(),
            host: "docs.example.org".to_owned(),
        })
    );
    let effects = app.apply(user(UserAction::CancelExternal));
    assert!(opened_urls(&effects).is_empty());
    assert_eq!(app.chat.link_warning, None);

    // "Visit site" without trusting: opens, and the next click warns again.
    app.apply(user(UserAction::OpenExternal {
        url: "https://docs.example.org/guide".to_owned(),
    }));
    let effects = app.apply(user(UserAction::ConfirmExternal { trust_host: false }));
    assert_eq!(
        opened_urls(&effects),
        vec!["https://docs.example.org/guide".to_owned()]
    );
    assert_eq!(app.chat.link_warning, None);
    let effects = app.apply(user(UserAction::OpenExternal {
        url: "https://docs.example.org/guide".to_owned(),
    }));
    assert!(opened_urls(&effects).is_empty());
    assert!(app.chat.link_warning.is_some());

    // Not a web link: neither opened nor warned about.
    app.apply(user(UserAction::CancelExternal));
    for odd in ["javascript:alert(1)", "file:///etc/passwd", "not a url"] {
        let effects = app.apply(user(UserAction::OpenExternal {
            url: odd.to_owned(),
        }));
        assert!(opened_urls(&effects).is_empty(), "{odd}");
        assert_eq!(app.chat.link_warning, None, "{odd}");
    }
    // Confirming with no warning open does nothing.
    let effects = app.apply(user(UserAction::ConfirmExternal { trust_host: true }));
    assert!(opened_urls(&effects).is_empty());
}

/// `READY` whose account trusts these patterns.
fn ready_trusting(domains: &[&str]) -> Value {
    let mut ready = ready_d();
    ready["user_settings"]["trusted_domains"] = json!(domains);
    ready
}

fn trusted_domain_patches(effects: &[Effect]) -> Vec<Vec<String>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::PatchUserSettings(patch),
                ..
            } => patch.trusted_domains.clone(),
            _ => None,
        })
        .collect()
}

#[test]
fn trust_host_writes_account_list() {
    // "Always trust" writes the account's list (Daily use 22c), never the settings file.
    let mut app = app_with(Some(local_settings()), ready_d());
    app.apply(user(UserAction::OpenExternal {
        url: "https://docs.example.org/guide".to_owned(),
    }));
    let effects = app.apply(user(UserAction::ConfirmExternal { trust_host: true }));
    assert_eq!(opened_urls(&effects).len(), 1);
    assert_eq!(
        trusted_domain_patches(&effects),
        vec![vec!["docs.example.org".to_owned()]]
    );
    assert!(
        saved_settings(&effects)
            .iter()
            .all(|file| file.trusted_domains.is_empty())
    );
    // Now trusted: it opens at once, on any path of the host.
    let effects = app.apply(user(UserAction::OpenExternal {
        url: "https://docs.example.org/other".to_owned(),
    }));
    assert_eq!(opened_urls(&effects).len(), 1);
    assert_eq!(app.chat.link_warning, None);

    // After a restart the account still trusts it; a logout forgets the account's list.
    let mut app = app_with(
        Some(local_settings()),
        ready_trusting(&["docs.example.org"]),
    );
    let effects = app.apply(user(UserAction::OpenExternal {
        url: "https://docs.example.org/again".to_owned(),
    }));
    assert_eq!(opened_urls(&effects).len(), 1);
    // Trusting another host adds it after the first.
    app.apply(user(UserAction::OpenExternal {
        url: "https://other.example.org/".to_owned(),
    }));
    let effects = app.apply(user(UserAction::ConfirmExternal { trust_host: true }));
    assert_eq!(
        trusted_domain_patches(&effects),
        vec![vec![
            "docs.example.org".to_owned(),
            "other.example.org".to_owned()
        ]]
    );
    app.apply(user(UserAction::OpenExternal {
        url: "https://docs.example.org/".to_owned(),
    }));
    assert_eq!(app.chat.link_warning, None);
    app.apply(user(UserAction::Logout));
    assert!(app.chat.links.trusted_domains.is_empty());
}

#[test]
fn trust_all_setting_skips_warning() {
    // "Trust all external links" is the original's `*` pattern in the trusted domains.
    let mut app = app_with(Some(local_settings()), ready_trusting(&["*"]));
    let effects = app.apply(user(UserAction::OpenExternal {
        url: "https://anything.example.net/x".to_owned(),
    }));
    assert_eq!(opened_urls(&effects).len(), 1);
    assert_eq!(app.chat.link_warning, None);

    // A `*.` pattern covers the domain and its subdomains.
    let mut app = app_with(Some(local_settings()), ready_trusting(&["*.example.net"]));
    for (url, opens) in [
        ("https://example.net/", true),
        ("https://a.b.example.net/", true),
        ("https://badexample.net/", false),
    ] {
        let effects = app.apply(user(UserAction::OpenExternal {
            url: url.to_owned(),
        }));
        assert_eq!(!opened_urls(&effects).is_empty(), opens, "{url}");
        app.apply(user(UserAction::CancelExternal));
    }
}

#[test]
fn old_settings_files_load_with_new_fields() {
    // A file from before Phase 5: the platform fills the new fields with the defaults.
    let defaults = LocalChatSettings::default();
    assert!(defaults.trusted_domains.is_empty());
    assert!(!defaults.hide_crosspost_nudge);
    let settings = local_settings();
    assert_eq!(*settings.chat, defaults);
    let app = app_with(Some(settings), ready_d());
    assert!(app.chat.links.trusted_domains.is_empty());
    assert!(!app.chat.announcements.hide_nudge);

    // A file with them: the nudge choice is taken over and kept; the trusted domains are
    // merged into the account's on `READY` and leave the file once the account holds them
    // (Daily use 22c).
    let mut saved = local_settings();
    saved.chat.trusted_domains = vec!["docs.example.org".to_owned()];
    saved.chat.hide_crosspost_nudge = true;
    let mut app = app_with(Some(saved), ready_d());
    assert_eq!(
        app.chat.links.trusted_domains,
        vec!["docs.example.org".to_owned()]
    );
    assert_eq!(app.chat.links.local, vec!["docs.example.org".to_owned()]);
    assert!(app.chat.announcements.hide_nudge);
    let effects = app.apply(user(UserAction::SidebarResized(300)));
    let written = saved_machine(&effects);
    assert_eq!(written.len(), 1);
    assert_eq!(
        app.local.as_ref().expect("loaded").trusted_domains,
        vec!["docs.example.org".to_owned()]
    );
    assert!(written[0].chat.hide_crosspost_nudge);
    // The merge answered: the account holds the list, which leaves the file.
    let mut answer = ready_d()["user_settings"].clone();
    answer["trusted_domains"] = serde_json::json!(["docs.example.org"]);
    let answer = serde_json::from_value(answer).expect("user settings");
    app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: flaxative_core::EffectId(0),
        settings: Box::new(answer),
    }));
    assert!(app.chat.links.local.is_empty());
    let effects = app.apply(user(UserAction::SidebarResized(310)));
    let written = saved_machine(&effects);
    assert_eq!(written.len(), 1);
    assert!(
        app.local
            .as_ref()
            .expect("loaded")
            .trusted_domains
            .is_empty()
    );
}

#[test]
fn phase5_stubs_emit_nothing() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(gateway("THREAD_CREATE", thread(THREAD, TEXT, true)));
    let before = app.chat.clone();
    let forum = Snowflake(901);
    let stubs = vec![
        // Thread administration and announcements have their behaviour since Text chat 40
        // (tests/chat_thread_admin.rs, tests/chat_announcements.rs).
        UserAction::Forum(ForumAction::SetSort(ForumSortOrder::CreationTime)),
        UserAction::Forum(ForumAction::SetLayout(ForumLayout::Grid)),
        UserAction::Forum(ForumAction::ToggleTag(Snowflake(5))),
        UserAction::Forum(ForumAction::ClearTags),
        UserAction::Forum(ForumAction::Search("x".to_owned())),
        UserAction::Forum(ForumAction::ClearSearch),
        UserAction::Forum(ForumAction::LoadOlder),
        UserAction::Forum(ForumAction::Retry),
        UserAction::Forum(ForumAction::OpenComposer { title: None }),
        UserAction::Forum(ForumAction::CloseComposer),
        UserAction::Forum(ForumAction::ComposerTitle("t".to_owned())),
        UserAction::Forum(ForumAction::ComposerTags(vec![Snowflake(5)])),
        UserAction::Forum(ForumAction::ComposerPreview(true)),
        UserAction::Forum(ForumAction::SubmitPost),
        UserAction::Forum(ForumAction::ToggleDefaultReaction(THREAD)),
        UserAction::Forum(ForumAction::FollowPost(THREAD, true)),
        UserAction::Forum(ForumAction::PinPost(THREAD, true)),
        UserAction::Forum(ForumAction::EditPostTags {
            post_id: THREAD,
            tags: vec![],
        }),
        UserAction::Forum(ForumAction::CopyPostLink(THREAD)),
        UserAction::Forum(ForumAction::Visible {
            forum_id: forum,
            post_ids: vec![THREAD],
        }),
    ];
    for action in stubs {
        let label = format!("{action:?}");
        let effects = app.apply(user(action));
        assert!(effects.is_empty(), "{label}: {effects:?}");
    }
    assert_eq!(app.chat, before);

    // The new results are taken without effect too (their reducers come with Tasks 39, 40).
    let _ = (
        ArchivedKind::Public,
        ArchivedKind::Private,
        ArchivedKind::MinePrivate,
    );
    let _ = ArchivedBefore::Thread(THREAD);
    let effects = app.apply(CoreEvent::Api(ApiResult::NotesPurged(
        serde_json::from_value(json!({"deleted_count": 0})).expect("purge result"),
    )));
    assert!(effects.is_empty());
}
