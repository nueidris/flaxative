//! Channel types in the sidebar, link channels, the external-link warning, personal notes and
//! the chat of a voice channel (Text chat plan, Task 43; spec §18.2, §18.2.3, §18.2.6,
//! §18.2.7); collapsing a category, synced with the guild settings (Daily use 17). The store is the devserver `textchat` scenario's READY with the channel types
//! of `fixtures/rest/channel_*.json` created in its guild, or the basic scenario in a call.

use flaxative_core::selectors::sidebar::{ChannelIcon, RowClick, row_icon};
use flaxative_core::voice::VoiceEvent;
use flaxative_core::{App, CoreEvent, Effect, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::dms::{self, HeaderButtonKind, notes};
use flaxative_ui::screens::main::modals::external_link;
use flaxative_ui::screens::main::{
    self, Message, calls, composer, header, messages, profile_popout,
};
use flaxative_ui::theme::icons::{self, IconName};
use flaxative_ui::widgets::message_content::embed;
use flaxative_ui::widgets::rich_text;
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::widget::space;
use iced::{Event, Point, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{CHARLIE, GENERAL, GUILD, HANGOUT, app_with_history, textchat_app, user, voice_state};
use headless::Harness;

/// The category of the `textchat` guild.
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const FORUM: Snowflake = Snowflake(1_554_245_923_565_994_001);
const MEDIA: Snowflake = Snowflake(1_554_245_923_565_994_002);
const LINK: Snowflake = Snowflake(1_554_245_923_565_994_003);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_994_004);
const VOICE: Snowflake = Snowflake(1_554_245_923_565_994_005);
const LOCKED: Snowflake = Snowflake(1_554_245_923_565_994_006);
const MATURE: Snowflake = Snowflake(1_554_245_923_565_994_007);
/// The user's own id, which is their personal notes' id.
const ME: Snowflake = Snowflake(CHARLIE);
/// `fixtures/rest/channel_link.json`'s URL: not a trusted host.
const URL: &str = "https://example.org/handbook/getting-started";

const CHANNEL_FORUM: &str = include_str!("../../../fixtures/rest/channel_forum.json");
const CHANNEL_MEDIA: &str = include_str!("../../../fixtures/rest/channel_media.json");
const CHANNEL_LINK: &str = include_str!("../../../fixtures/rest/channel_link.json");
const CHANNEL_NEWS: &str = include_str!("../../../fixtures/rest/channel_announcement.json");
const CHANNEL_VOICE: &str = include_str!("../../../fixtures/rest/channel_voice.json");
const CHANNEL_TEXT: &str = include_str!("../../../fixtures/rest/channel_text.json");
const CHANNEL_NOTES: &str = include_str!("../../../fixtures/rest/channel_personal_notes.json");

fn told(actions: Vec<UserAction>) -> Vec<String> {
    actions.iter().map(|action| format!("{action:?}")).collect()
}

fn create(app: &mut App, channel: Value) {
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("CHANNEL_CREATE", channel).expect("a channel"),
    ));
}

/// `fixture` moved into the `textchat` guild's category with `id` and `position`.
fn in_guild(fixture: &str, id: Snowflake, position: u32) -> Value {
    let mut channel: Value = serde_json::from_str(fixture).expect("channel fixture");
    channel["id"] = json!(id.to_string());
    channel["guild_id"] = json!(GUILD.to_string());
    channel["parent_id"] = json!(LOBBY.to_string());
    channel["position"] = json!(position);
    channel["permission_overwrites"] = json!([]);
    channel
}

/// The `textchat` scenario with every guild channel type in the Lobby, the guild selected.
fn guild_app() -> App {
    let mut app = textchat_app(None);
    create(&mut app, in_guild(CHANNEL_NEWS, NEWS, 10));
    create(&mut app, in_guild(CHANNEL_FORUM, FORUM, 11));
    create(&mut app, in_guild(CHANNEL_MEDIA, MEDIA, 12));
    create(&mut app, in_guild(CHANNEL_LINK, LINK, 13));
    let mut locked = in_guild(CHANNEL_TEXT, LOCKED, 14);
    locked["name"] = json!("staff");
    // Hidden from @everyone, shown to the user.
    locked["permission_overwrites"] = json!([
        {"id": GUILD.to_string(), "type": 0, "allow": "0", "deny": "1024"},
        {"id": ME.to_string(), "type": 1, "allow": "1024", "deny": "0"}
    ]);
    create(&mut app, locked);
    let mut mature = in_guild(CHANNEL_TEXT, MATURE, 15);
    mature["name"] = json!("after-dark");
    mature["nsfw"] = json!(true);
    create(&mut app, mature);
    // The scenario's @everyone may not connect; here it may.
    let mut voice = in_guild(CHANNEL_VOICE, VOICE, 16);
    voice["permission_overwrites"] = json!([
        {"id": GUILD.to_string(), "type": 0, "allow": "1048576", "deny": "0"}
    ]);
    create(&mut app, voice);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// The `textchat` scenario with the user's personal notes, the DM list open.
fn notes_app() -> App {
    let mut app = textchat_app(None);
    let mut notes: Value = serde_json::from_str(CHANNEL_NOTES).expect("notes fixture");
    notes["id"] = json!(ME.to_string());
    create(&mut app, notes);
    app
}

fn item(app: &App, id: Snowflake) -> main::ChannelItem {
    main::model(app)
        .sidebar
        .sections
        .iter()
        .flat_map(|section| section.channels.iter())
        .find(|channel| channel.id == id)
        .cloned()
        .unwrap_or_else(|| panic!("{id:?} in the sidebar"))
}

#[test]
fn guild_typing_rows_follow_synced_modes_and_expiry() {
    use flaxative_core::settings::{PrefsChange, SettingsAction};
    use fluxer_proto::prefs::{ChannelTypingMode, SyncedPreferences};
    let mut app = guild_app();
    // The base guild already contains a channel called releases. Give NEWS an
    // unambiguous label so the screenshot crop cannot select the wrong channel.
    let mut news = serde_json::to_value(&app.channels.by_id[&NEWS]).expect("json");
    news["name"] = json!("typing-fixture-news");
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("CHANNEL_UPDATE", news).expect("a channel"),
    ));
    let ada = Snowflake(common::ADA);
    if flaxative_core::notif_settings::is_collapsed(&app, LOBBY) {
        user(&mut app, UserAction::ToggleCategory { channel_id: LOBBY });
    }
    // A known synthetic user not referenced by any other surface isolates image demand.
    let typer = Snowflake(1_554_245_923_565_994_998);
    let mut partial = app.users.get(ada).expect("known Ada").clone();
    partial.id = typer;
    partial.avatar = Some("0123456789abcdef0123456789abcdef".to_owned());
    app.users.by_id.insert(typer, partial);
    let mode = |app: &mut App, mode: ChannelTypingMode| {
        let mut prefs = SyncedPreferences::default();
        prefs.accessibility.channel_typing_indicator_mode = mode.into();
        let mut settings = app
            .user_settings
            .queue
            .settings()
            .expect("settings")
            .clone();
        settings.apply(&fluxer_proto::models::UserSettingsPatch {
            synced_preferences: Some(Some(prefs.encode())),
            ..Default::default()
        });
        app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
            settings,
        )));
    };
    let start = |app: &mut App, user_id| {
        app.apply(CoreEvent::Gateway(GatewayEvent::TypingStart {
            channel_id: NEWS,
            user_id,
            timestamp: 1_794_492_130,
            guild_id: Some(GUILD),
        }))
    };
    assert!(item(&app, NEWS).typing.is_none());
    let _ = start(&mut app, ME);
    assert!(
        flaxative_core::typing_users(&app, NEWS).is_empty(),
        "own typing is ignored"
    );
    let _ = start(&mut app, Snowflake(999));
    assert!(
        item(&app, NEWS).typing.is_none(),
        "unknown users are not presentable"
    );
    let _first_expiry = start(&mut app, typer)
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, .. } => Some(id),
            _ => None,
        })
        .expect("gateway expiry timer");
    let shown = item(&app, NEWS).typing.expect("avatars by default");
    assert_eq!(shown.avatars.len(), 1);
    let flaxative_core::Avatar::Remote(image) = &shown.avatars[0] else {
        panic!("fixture avatar");
    };
    let local = Local::default();
    let (still, _) = main::media::wanted(&main::model(&app), &app, &local);
    assert!(still.contains(&image.still));
    // Actual row draws from the same model. The dots-only and hidden modes make no avatar demand.
    let mut harness = Harness::new();
    let mut row_pixels = Vec::new();
    let channel_name = item(&app, NEWS).name;
    for choice in [
        ChannelTypingMode::IndicatorOnly,
        ChannelTypingMode::Hidden,
        ChannelTypingMode::Avatars,
    ] {
        mode(&mut app, choice);
        let actual = main::model(&app);
        let rail = main::RailModel::solo(&app);
        let mut frame = harness.frame(main::view(&actual, &rail, &local, &app));
        let bounds = harness
            .placed_texts(&mut frame)
            .into_iter()
            .find(|(label, _)| label == &channel_name)
            .expect("the typing channel is drawn")
            .1;
        let pixels = harness.draw(&frame, Point::ORIGIN, "channel_typing_mode");
        // Capture the actual sidebar row from its label to the right edge.
        let sidebar_right = f32::from(actual.sidebar.width) + 72.0;
        let mut crop = Vec::new();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "fixture row lies inside viewport"
        )]
        for y in bounds.y.floor() as usize..(bounds.y + bounds.height).ceil() as usize {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "fixture row lies inside viewport"
            )]
            for x in bounds.x.floor() as usize..sidebar_right.floor() as usize {
                crop.extend(headless::pixel(&pixels, x, y));
            }
        }
        row_pixels.push(crop);
        let (still, _) = main::media::wanted(&actual, &app, &local);
        assert_eq!(
            still.contains(&image.still),
            choice == ChannelTypingMode::Avatars
        );
        let typing = item(&app, NEWS).typing;
        match choice {
            ChannelTypingMode::IndicatorOnly => assert!(typing.expect("dots").avatars.is_empty()),
            ChannelTypingMode::Hidden => assert!(typing.is_none()),
            ChannelTypingMode::Avatars => assert_eq!(typing.expect("avatars").avatars.len(), 1),
        }
    }
    assert_ne!(
        row_pixels[0], row_pixels[1],
        "dots-only and hidden draw different channel rows"
    );
    assert_ne!(
        row_pixels[0], row_pixels[2],
        "avatars and dots-only draw different channel rows"
    );
    let _ = app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::WritePrefs(vec![PrefsChange::ChannelTypingIndicatorMode(
            ChannelTypingMode::Hidden,
        )]),
    )));
    assert!(
        item(&app, NEWS).typing.is_none(),
        "optimistic write affects the row"
    );
    // Use fresh settings for subsequent gateway/expiry checks (not an outstanding local write).
    let mut app = guild_app();
    let expiry = start(&mut app, ada)
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, .. } => Some(id),
            _ => None,
        })
        .expect("second gateway expiry");
    user(&mut app, UserAction::SelectChannel(NEWS));
    assert!(
        item(&app, NEWS).typing.is_none(),
        "selected rows never show the sidebar indicator"
    );
    assert!(
        !flaxative_core::typing_users(&app, NEWS).is_empty(),
        "composer state unaffected"
    );
    user(&mut app, UserAction::SelectChannel(GENERAL));
    assert!(item(&app, NEWS).typing.is_some());
    app.apply(CoreEvent::Timer(expiry));
    assert!(item(&app, NEWS).typing.is_none());
    let _ = start(&mut app, ada);
    let blocked = GatewayEvent::from_dispatch(
        "RELATIONSHIP_ADD",
        json!({
            "id": ada.to_string(), "type": 2,
        }),
    )
    .expect("blocked relationship");
    app.apply(CoreEvent::Gateway(blocked));
    assert!(
        item(&app, NEWS).typing.is_none(),
        "blocked users do not appear"
    );
}

#[test]
fn icon_for_every_channel_type() {
    let table = [
        (ChannelIcon::Text, IconName::TextChannel),
        (ChannelIcon::TextLocked, IconName::LockedTextChannel),
        (ChannelIcon::TextMature, IconName::MatureTextChannel),
        (ChannelIcon::Announcement, IconName::AnnouncementChannel),
        (
            ChannelIcon::AnnouncementLocked,
            IconName::LockedAnnouncementChannel,
        ),
        (
            ChannelIcon::AnnouncementMature,
            IconName::MatureAnnouncementChannel,
        ),
        (ChannelIcon::Voice, IconName::VoiceChannel),
        (ChannelIcon::VoiceLocked, IconName::LockedVoiceChannel),
        (ChannelIcon::VoiceMature, IconName::MatureVoiceChannel),
        (ChannelIcon::VoiceNoConnect, IconName::NoConnectChannel),
        (ChannelIcon::VoiceEncrypted, IconName::EncryptedVoiceChannel),
        (ChannelIcon::Link, IconName::LinkChannel),
        (ChannelIcon::LinkLocked, IconName::LockedLinkChannel),
        (ChannelIcon::LinkMature, IconName::MatureLinkChannel),
        (ChannelIcon::Forum, IconName::ForumChannel),
        (ChannelIcon::ForumLocked, IconName::LockedForumChannel),
        (ChannelIcon::Media, IconName::ImagesSquare),
        (ChannelIcon::Thread, IconName::Chats),
        (ChannelIcon::Notes, IconName::NotePencilBold),
        (ChannelIcon::Category, IconName::CaretDown),
    ];
    for (channel, icon) in table {
        assert_eq!(icons::for_channel(channel), icon, "{channel:?}");
    }
    for icon in IconName::ALL {
        let svg = std::str::from_utf8(icon.bytes()).expect("an SVG is text");
        assert!(svg.contains("<svg") && svg.contains("viewBox"), "{icon:?}");
    }

    // The rows carry the store's icon for every channel.
    let app = guild_app();
    let expected = [
        (GENERAL, ChannelIcon::Text),
        (NEWS, ChannelIcon::Announcement),
        (FORUM, ChannelIcon::Forum),
        (MEDIA, ChannelIcon::Media),
        (LINK, ChannelIcon::Link),
        (LOCKED, ChannelIcon::TextLocked),
        (MATURE, ChannelIcon::TextMature),
        (VOICE, ChannelIcon::Voice),
    ];
    for (id, icon) in expected {
        let row = item(&app, id);
        assert_eq!(row.icon, icon, "{id:?}");
        assert_eq!(row.icon, row_icon(&app, &app.channels.by_id[&id]));
    }

    // The header shows the open channel's icon.
    let mut app = app;
    assert_eq!(main::model(&app).header.icon, Some(ChannelIcon::Text));
    user(&mut app, UserAction::SelectChannel(FORUM));
    assert_eq!(main::model(&app).header.icon, Some(ChannelIcon::Forum));
    user(&mut app, UserAction::SelectChannel(MATURE));
    assert_eq!(main::model(&app).header.icon, Some(ChannelIcon::TextMature));
}

/// A channel without a name is named after its type (`ChannelUtils.getName`, #479): its
/// sidebar row, and a mention of it in a message.
#[test]
fn unnamed_channels_show_their_type_label() {
    let mut app = guild_app();
    let unnamed = [
        (NEWS, false, "Announcement"),
        (FORUM, false, "Forum"),
        (MEDIA, false, "Media"),
        (LINK, false, "Link"),
        (VOICE, false, "Voice"),
        (MATURE, true, "Text (mature)"),
        (LOCKED, false, "Text"),
    ];
    for (id, nsfw, _) in unnamed {
        let mut channel = serde_json::to_value(&app.channels.by_id[&id]).expect("json");
        channel["name"] = Value::Null;
        channel["nsfw"] = json!(nsfw);
        app.apply(CoreEvent::Gateway(
            GatewayEvent::from_dispatch("CHANNEL_UPDATE", channel).expect("a channel"),
        ));
    }
    for (id, _, label) in unnamed {
        assert_eq!(item(&app, id).name, label, "{id:?}");
        assert_eq!(
            flaxative_core::channels::name_or_type_label(&app.channels.by_id[&id]),
            label
        );
    }
    // A named channel keeps its name; the rest of the table.
    assert_eq!(item(&app, GENERAL).name, "general");
    let mut channel = app.channels.by_id[&GENERAL].clone();
    channel.name = Some("  ".to_owned());
    for (kind, nsfw, label) in [
        (
            fluxer_proto::ChannelType::GuildVoice,
            true,
            "Voice (mature)",
        ),
        (fluxer_proto::ChannelType::GuildLink, true, "Link (mature)"),
        (
            fluxer_proto::ChannelType::GuildAnnouncement,
            true,
            "Announcement (mature)",
        ),
        (fluxer_proto::ChannelType::GuildCategory, false, "Category"),
        (fluxer_proto::ChannelType::PublicThread, false, "Thread"),
        (fluxer_proto::ChannelType::PrivateThread, false, "Thread"),
        (
            fluxer_proto::ChannelType::AnnouncementThread,
            false,
            "Thread",
        ),
        (fluxer_proto::ChannelType::GuildText, false, "Text"),
    ] {
        channel.r#type = kind;
        channel.nsfw = nsfw;
        assert_eq!(
            flaxative_core::channels::name_or_type_label(&channel),
            label
        );
    }
}

#[test]
fn link_row_click_emits_open_external() {
    let app = guild_app();
    let link = item(&app, LINK);
    assert_eq!(link.click, RowClick::OpenLink(URL.to_owned()));
    assert_eq!(link.on_press(), Message::OpenExternal(URL.to_owned()));
    let mut local = Local::default();
    assert_eq!(
        told(main::update(&mut local, link.on_press(), &app)),
        [format!("OpenExternal {{ url: {URL:?} }}")]
    );
    // The others: a forum is selected, a voice channel joined.
    assert_eq!(item(&app, FORUM).on_press(), Message::SelectChannel(FORUM));
    assert_eq!(
        item(&app, VOICE).on_press(),
        Message::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: VOICE,
        }
    );

    // Through the store: an untrusted host asks first, the selection does not move.
    let mut app = app;
    user(
        &mut app,
        UserAction::OpenExternal {
            url: URL.to_owned(),
        },
    );
    assert!(app.chat.link_warning.is_some());
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
}

#[test]
fn warning_modal_strings_and_trust_checkbox() {
    let mut app = guild_app();
    user(
        &mut app,
        UserAction::OpenExternal {
            url: URL.to_owned(),
        },
    );
    let mut local = Local::default();
    let model = external_link::model(&app, &local.links).expect("the warning");
    assert_eq!(external_link::TITLE, "External link warning");
    assert_eq!(model.leaving, "You are about to leave Fluxer");
    assert_eq!(
        external_link::CAUTION,
        "External links can be dangerous. Be careful."
    );
    assert_eq!(external_link::DESTINATION, "Destination URL:");
    assert_eq!(model.url, URL);
    assert_eq!(model.host, "example.org");
    assert_eq!(
        model.trust_label.concat(),
        "Always trust example.org and skip this warning next time"
    );
    assert!(!model.trust);
    assert_eq!(
        (external_link::CANCEL, external_link::VISIT_SITE),
        ("Cancel", "Visit site")
    );

    // Drawn: every string is on the card.
    let mut harness = Harness::new();
    let mut frame = harness.frame(external_link::over(space().into(), &model, |m| m));
    let texts = harness.texts(&mut frame);
    for wanted in [
        external_link::TITLE,
        model.leaving.as_str(),
        external_link::CAUTION,
        external_link::DESTINATION,
        URL,
        "Cancel",
        "Visit site",
    ] {
        assert!(
            texts.iter().any(|text| text == wanted),
            "{wanted} in {texts:?}"
        );
    }

    // The box, then "Visit site": the host is trusted and the link opens.
    let actions = main::update(
        &mut local,
        Message::ExternalLink(external_link::Message::Trust(true)),
        &app,
    );
    assert!(actions.is_empty());
    assert!(
        external_link::model(&app, &local.links)
            .expect("open")
            .trust
    );
    let actions = main::update(
        &mut local,
        Message::ExternalLink(external_link::Message::Visit),
        &app,
    );
    assert_eq!(
        told(actions.clone()),
        ["ConfirmExternal { trust_host: true }"]
    );
    assert!(!local.links.trust, "the next warning starts unticked");
    let effects: Vec<Effect> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(url) if url.as_str() == URL))
    );
    assert!(app.chat.link_warning.is_none());
    user(
        &mut app,
        UserAction::OpenExternal {
            url: URL.to_owned(),
        },
    );
    assert!(app.chat.link_warning.is_none(), "trusted now");

    // "Cancel" closes another one.
    user(
        &mut app,
        UserAction::OpenExternal {
            url: "https://other.example/".to_owned(),
        },
    );
    assert!(app.chat.link_warning.is_some());
    let actions = main::update(
        &mut local,
        Message::ExternalLink(external_link::Message::Cancel),
        &app,
    );
    assert_eq!(told(actions), ["CancelExternal"]);
}

#[test]
fn markdown_and_embed_links_go_through_warning() {
    let mut app = guild_app();
    let mut local = Local::default();
    let message = Snowflake(1);
    let opened = format!("OpenExternal {{ url: {URL:?} }}");
    let markdown = main::update(
        &mut local,
        Message::Messages(messages::Message::RichText {
            message,
            event: rich_text::Message::LinkClicked(URL.to_owned()),
        }),
        &app,
    );
    assert_eq!(told(markdown.clone()), std::slice::from_ref(&opened));
    let embed = main::update(
        &mut local,
        Message::Messages(messages::Message::Embed {
            message,
            event: embed::Message::OpenUrl(URL.to_owned()),
        }),
        &app,
    );
    assert_eq!(told(embed), std::slice::from_ref(&opened));
    let bio = Message::Profile(profile_popout::Message::Link(URL.to_owned())).into_action();
    assert_eq!(told(bio.into_iter().collect()), [opened]);
    // Not a link: nothing.
    let junk = main::update(
        &mut local,
        Message::Messages(messages::Message::RichText {
            message,
            event: rich_text::Message::LinkClicked("not a url".to_owned()),
        }),
        &app,
    );
    assert!(junk.is_empty());

    for action in markdown {
        app.apply(CoreEvent::User(action));
    }
    assert_eq!(
        app.chat
            .link_warning
            .as_ref()
            .map(|warning| warning.url.as_str()),
        Some(URL)
    );
}

#[test]
fn notes_entry_first_with_fill_icon() {
    // The entry is the store's notes channel; without it there is no entry.
    let mut app = notes_app();
    let mut gone: Value = serde_json::from_str(CHANNEL_NOTES).expect("notes fixture");
    gone["id"] = json!(ME.to_string());
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("CHANNEL_DELETE", gone).expect("a channel"),
    ));
    assert_eq!(
        main::model(&app).sidebar.notes,
        None,
        "only while the store has the channel"
    );

    let app = notes_app();
    let model = main::model(&app);
    let entry = model.sidebar.notes.expect("the notes entry");
    assert_eq!(entry.channel_id, ME);
    assert_eq!(entry.icon, IconName::NotePencil);
    assert!(!entry.selected);
    let rows = model.sidebar.dms.expect("the DM list");
    assert!(
        rows.iter().all(|row| row.channel_id != ME),
        "not among the DMs"
    );

    // Drawn under "Friends" (Daily use 33, `DirectMessageList.tsx:543-600`), above "Direct
    // messages"; a click opens the notes, a right click its menu.
    let local = Local::default();
    let mut harness = Harness::new();
    let long_list = rows.iter().cycle().take(100).cloned().collect::<Vec<_>>();
    assert_eq!(long_list.len(), 100);
    let mut frame = harness.frame(dms::list(
        &long_list,
        Some(&entry),
        None,
        &local.media,
        None,
    ));
    let texts = harness.texts(&mut frame);
    let notes_at = texts.iter().position(|text| text == notes::PERSONAL_NOTES);
    let header_at = texts.iter().position(|text| text == dms::DIRECT_MESSAGES);
    assert!(notes_at.is_some() && notes_at < header_at, "{texts:?}");
    let friends_at = texts.iter().position(|text| text == main::friends::FRIENDS);
    assert!(friends_at < notes_at, "{texts:?}");
    harness.event(
        &mut frame,
        Point::new(100.0, 220.0),
        &iced::Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: -10.0 },
        }),
    );
    // Discrete mouse input now glides. Let the real list settle before checking
    // that the pinned entry is still clickable above the scrolled rows.
    let start = std::time::Instant::now();
    for tick in 0..14 {
        harness.event(
            &mut frame,
            Point::new(100.0, 220.0),
            &iced::Event::Window(iced::window::Event::RedrawRequested(
                start + std::time::Duration::from_millis(16 * tick),
            )),
        );
    }
    let below_friends = notes::ENTRY_TOP + notes::ENTRY_HEIGHT;
    let at = Point::new(
        100.0,
        below_friends + notes::ENTRY_TOP + notes::ENTRY_HEIGHT / 2.0,
    );
    let clicked = harness.click(&mut frame, at, mouse::Button::Left);
    assert!(clicked.contains(&Message::SelectChannel(ME)), "{clicked:?}");
    let menu = harness.click(&mut frame, at, mouse::Button::Right);
    assert!(
        menu.iter().any(|message| matches!(
            message,
            Message::Dms(dms::Message::Notes(notes::Message::OpenMenu(_)))
        )),
        "{menu:?}"
    );
}

#[test]
fn notes_header_has_no_call_buttons() {
    let mut app = notes_app();
    user(&mut app, UserAction::SelectChannel(ME));
    let model = main::model(&app);
    assert_eq!(model.header.channel_name.as_deref(), Some("Personal notes"));
    assert_eq!(model.header.icon, Some(ChannelIcon::Notes));
    assert!(!model.header.has_members);
    assert!(model.sidebar.notes.expect("entry").selected);
    assert_eq!(calls::dm_header::button_model(&app), None);
    let buttons: Vec<HeaderButtonKind> = dms::header_model(&app)
        .expect("the notes header")
        .buttons
        .iter()
        .map(|button| button.kind)
        .collect();
    assert_eq!(buttons, [HeaderButtonKind::Pins]);
}

#[test]
fn purge_confirm_flow() {
    let app = notes_app();
    let mut local = Local::default();
    let notes = |message| Message::Dms(dms::Message::Notes(message));
    let actions = main::update(
        &mut local,
        notes(notes::Message::OpenMenu(Point::new(40.0, 60.0))),
        &app,
    );
    assert!(actions.is_empty());
    assert_eq!(local.account.dms.notes.menu, Some(Point::new(40.0, 60.0)));

    // The menu's one item asks first.
    let mut harness = Harness::new();
    let mut frame = harness.frame(notes::overlay(
        space().into(),
        &local.account.dms.notes,
        |m| m,
    ));
    assert!(
        harness
            .texts(&mut frame)
            .iter()
            .any(|t| t == notes::PURGE_PERSONAL_NOTES)
    );
    assert!(main::update(&mut local, notes(notes::Message::AskPurge), &app).is_empty());
    assert_eq!(local.account.dms.notes.menu, None);
    assert!(local.account.dms.notes.confirm);
    let mut frame = harness.frame(notes::overlay(
        space().into(),
        &local.account.dms.notes,
        |m| m,
    ));
    let texts = harness.texts(&mut frame);
    for wanted in [
        notes::PURGE_PERSONAL_NOTES,
        notes::PURGE_DESCRIPTION,
        "Cancel",
        "Purge",
    ] {
        assert!(
            texts.iter().any(|text| text == wanted),
            "{wanted} in {texts:?}"
        );
    }

    // Cancel: nothing is purged.
    assert!(main::update(&mut local, notes(notes::Message::Cancel), &app).is_empty());
    assert!(!local.account.dms.notes.confirm);
    // Purge.
    main::update(&mut local, notes(notes::Message::AskPurge), &app);
    let actions = main::update(&mut local, notes(notes::Message::Purge), &app);
    assert_eq!(told(actions), ["PurgeNotes { confirmed: true }"]);
    assert!(!local.account.dms.notes.confirm);
}

/// In #Hangout and looking at it (as `call_view.rs`): joined, the room up.
fn in_hangout() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
            .expect("a voice server update"),
    ));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    common::voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

#[test]
fn voice_channel_chat_is_text_chat_view() {
    let mut app = in_hangout();
    // Ada writes in #Hangout's chat.
    let mut message: Value = serde_json::to_value(common::message(
        common::NEW,
        common::ADA,
        "2026-11-11T14:04:00Z",
        "anyone hear me?",
    ))
    .expect("a message");
    message["channel_id"] = json!(HANGOUT.to_string());
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("MESSAGE_CREATE", message).expect("MESSAGE_CREATE"),
    ));

    // Chat hidden: the header's chat button counts it.
    let model = main::model(&app);
    assert_eq!(model.header.chat_unread, 1);
    assert_eq!(
        header::chat_label(false, 1),
        "Show chat with 1 unread message"
    );
    assert_eq!(
        header::chat_label(false, 12),
        "Show chat with 12 unread messages"
    );
    assert_eq!(header::chat_label(false, 0), "Show chat");
    assert_eq!(header::chat_label(true, 3), "Hide chat");
    assert_eq!(header::unread_badge(12), "9+");

    // Chat shown: the channel's existing message view and composer beside the live stage.
    let mut local = Local::default();
    local.account.messages.sync(&app);
    local.call.server_voice_chat_open = true;
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert!(harness.has_focusable(&mut frame, flaxative_ui::widgets::composer::EDITOR_ID));
    let composer = composer::model(&app, HANGOUT, &composer::ComposerOptions::default());
    assert_eq!(composer.placeholder, "Message #Hangout");
    assert!(composer.can_send && composer.can_attach);
    assert!(!composer.buttons.is_empty(), "emoji, GIFs, stickers");
}

#[test]
fn category_click_collapses_through_the_store() {
    let mut app = guild_app();
    let mut local = Local::default();
    // The category header's click asks the store; nothing is kept in the window (the rows
    // it then hides are drawn by `voice_sidebar`'s `collapsed_category_…` test).
    let toggle = Message::ToggleCategory(LOBBY);
    let actions = main::update(&mut local, toggle.clone(), &app);
    assert_eq!(
        told(actions.clone()),
        told(vec![UserAction::ToggleCategory { channel_id: LOBBY }])
    );
    assert_eq!(
        told(toggle.clone().into_action().into_iter().collect()),
        told(actions.clone())
    );
    for action in actions {
        user(&mut app, action);
    }
    assert!(flaxative_core::notif_settings::is_collapsed(&app, LOBBY));
    // And expands again.
    for action in main::update(&mut local, toggle, &app) {
        user(&mut app, action);
    }
    assert!(!flaxative_core::notif_settings::is_collapsed(&app, LOBBY));
}

/// The user's role in the `textchat` scenario, given MANAGE_CHANNELS: the channel list is
/// then drawn through `widgets::reorder` (Server administration 32).
fn may_drag(app: &mut App) {
    let mut role: Value = serde_json::from_str(TEXTCHAT_ROLE).expect("role");
    role["permissions"] = json!("2252264207543376");
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "GUILD_ROLE_UPDATE_BULK",
            json!({"guild_id": GUILD.to_string(), "roles": [role]}),
        )
        .expect("a role update"),
    ));
}

/// The scenario's "Moderators" role (`textchat_ready.json`), which the user holds.
const TEXTCHAT_ROLE: &str = r#"{"id":"1554245932155928576","name":"Moderators","color":15105570,"position":1,"hoist_position":null,"permissions":"2252264207543360","hoist":true,"mentionable":true,"icon":null,"unicode_emoji":null}"#;

#[test]
fn draggable_rows_keep_clicks_collapse_and_menus() {
    // The rows report the pointer for the 220 ms hover preload (#1259, tested in
    // `dm_preview_preload.rs`): the pointer's first event over a row says it entered.
    let without_row_hover = |published: Vec<Message>| -> Vec<Message> {
        published
            .into_iter()
            .filter(|message| !matches!(message, Message::ChannelRowHover { .. }))
            .collect()
    };
    let mut app = guild_app();
    may_drag(&mut app);
    assert!(flaxative_core::admin::reorder::draggable(&app, NEWS));

    let local = Local::default();
    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let placed = harness.placed_texts(&mut frame);
    let at = |label: &str| {
        placed
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label:?} is drawn"))
            .1
            .center()
    };
    let (news, lobby) = (at("staff"), at("Lobby"));
    assert_eq!(
        harness.click(&mut frame, news, mouse::Button::Left),
        [Message::SelectChannel(LOCKED)]
    );
    assert_eq!(
        harness.click(&mut frame, lobby, mouse::Button::Left),
        [Message::ToggleCategory(LOBBY)]
    );
    let right = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right));
    assert!(matches!(
        without_row_hover(harness.event(&mut frame, news, &right))[..],
        [Message::Menus(main::menus::Message::Open {
            target: main::menus::Target::Channel(LOCKED),
            ..
        })]
    ));
    assert!(matches!(
        without_row_hover(harness.event(&mut frame, lobby, &right))[..],
        [Message::Menus(main::menus::Message::Open {
            target: main::menus::Target::Category(LOBBY),
            ..
        })]
    ));

    // Collapsed, the category keeps the rows it keeps without the drag.
    drop(frame);
    user(&mut app, UserAction::ToggleCategory { channel_id: LOBBY });
    let mut plain = guild_app();
    user(&mut plain, UserAction::ToggleCategory { channel_id: LOBBY });
    let mut texts = |app: &App| {
        let model = main::model(app);
        let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), &local, app));
        harness.texts(&mut frame)
    };
    let (dragging, plain) = (texts(&app), texts(&plain));
    assert_eq!(dragging, plain);
}
