//! Expressions (Text chat plan, Task 14; spec §6.2 "Expressions", §3.4): guild emoji and
//! stickers, the emoji picker's sections and usability, frecency, the synced preferences
//! (debounced writes that preserve every other field), soundboard favourites (#92), the GIF
//! picker (debounces, auto-send, register-share), stickers and saved media.

use std::time::Duration;

use flaxative_core::AccountLocal;
use flaxative_core::chat::expressions::{
    EmojiPickerModel, PickerFilter, SectionIcon, Usability, emoji_picker, gif_picker, meme_picker,
    sticker_picker, usable,
};
use flaxative_core::chat::{EmojiRef, GifRef, GifView, PickTarget, UploadEvent};
use flaxative_core::selectors::quick_reactions;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    LocalSettings, PersistOp, PersistResult, TimerId, UserAction,
};
use flaxative_emoji::{Frecency, SkinTone};
use fluxer_proto::gateway::Envelope;
use fluxer_proto::models::{
    FavoriteMeme, Gif, GifFeatured, GuildEmoji, SendMessageRequest, UserSettings,
};
use fluxer_proto::prefs::{SyncedPreferences, wire};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PREFS: &str = include_str!("../../../fixtures/prefs/synced_preferences.b64");
const GUILD_EMOJIS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/guild_emojis_update.json");
const GUILD_STICKERS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/guild_stickers_update.json");
const MEMES: &str = include_str!("../../../fixtures/rest/memes.json");
const MEME_CREATE: &str = include_str!("../../../fixtures/gateway/favorite_meme_create.json");
const MEME_DELETE: &str = include_str!("../../../fixtures/gateway/favorite_meme_delete.json");
const GIFS_SEARCH: &str = include_str!("../../../fixtures/rest/gifs_search.json");
const GIFS_FEATURED: &str = include_str!("../../../fixtures/rest/gifs_featured.json");

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The `READY` fixture's guild: the user owns it.
const HOME: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// A text channel of `HOME`.
const HOME_TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// A second guild added to `READY` here; the user is a plain member.
const OTHER: Snowflake = Snowflake(1_554_245_914_976_059_393);
const OTHER_TEXT: Snowflake = Snowflake(1_554_245_999_000_000_001);
/// The `READY` fixture's DM.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

const HOME_EMOJI: Snowflake = Snowflake(1_554_300_000_000_000_001);
const HOME_EMOJI_NEWER: Snowflake = Snowflake(1_554_300_000_000_000_002);
const OTHER_EMOJI: Snowflake = Snowflake(1_554_300_000_000_000_101);
const HOME_STICKER: Snowflake = Snowflake(1_554_300_000_000_000_201);

/// `VIEW_CHANNEL | SEND_MESSAGES | READ_MESSAGE_HISTORY | CONNECT`.
const PLAIN: u64 = 1_117_184;
const USE_EXTERNAL_EMOJIS: u64 = 1 << 18;
const USE_EXTERNAL_STICKERS: u64 = 1 << 37;

fn ready_json(prefs: Option<&str>, other_everyone: u64) -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut ready = frame["d"].clone();
    let home = &mut ready["guilds"][0];
    home["emojis"] = json!([
        {"id": HOME_EMOJI.0.to_string(), "name": "blobwave", "animated": false},
        {"id": HOME_EMOJI_NEWER.0.to_string(), "name": "partyblob", "animated": true},
    ]);
    home["stickers"] = json!([{
        "id": HOME_STICKER.0.to_string(), "name": "wave", "description": "hi",
        "tags": ["hello"], "animated": false
    }]);
    let other = json!({
        "id": OTHER.0.to_string(),
        "properties": {
            "id": OTHER.0.to_string(), "name": "Other", "icon": null, "banner": null,
            "owner_id": "1554240000000000099", "system_channel_id": null, "features": []
        },
        "channels": [{
            "id": OTHER_TEXT.0.to_string(), "type": 0, "guild_id": OTHER.0.to_string(),
            "name": "general", "position": 0, "parent_id": null, "permission_overwrites": []
        }],
        "emojis": [{"id": OTHER_EMOJI.0.to_string(), "name": "otherblob", "animated": false}],
        "stickers": [],
        "members": [],
        "member_count": 2,
        "roles": [{
            "id": OTHER.0.to_string(), "name": "@everyone", "color": 0, "position": 0,
            "permissions": other_everyone.to_string(), "hoist": false, "mentionable": false
        }],
        "joined_at": "2025-01-01T00:00:00Z",
        "unavailable": false
    });
    ready["guilds"][1] = other;
    if let Some(prefs) = prefs {
        ready["user_settings"]["synced_preferences"] = json!(prefs);
    }
    ready
}

fn ready_with(prefs: Option<&str>, other_everyone: u64) -> ReadyPayload {
    serde_json::from_value(ready_json(prefs, other_everyone)).expect("ready payload")
}

fn well_known(global_expressions: bool) -> WellKnown {
    let mut value: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    if global_expressions {
        value["limits"]["rules"][0]["overrides"]["feature_global_expressions"] = json!(1);
    }
    serde_json::from_value(value).expect("well_known")
}

fn logged_in(well_known: WellKnown) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    log_in(&mut app, well_known);
    app
}

/// Logged in on a machine whose settings file holds `settings` (the startup load first, as
/// the runtime sends it).
fn logged_in_from(settings: LocalSettings) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    log_in(&mut app, well_known(false));
    app
}

fn log_in(app: &mut App, well_known: WellKnown) {
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
}

/// Logged in, `READY` received (with `prefs` as the synced preferences), the meme fetch
/// answered with nothing.
fn app_full(prefs: Option<&str>, other_everyone: u64, global_expressions: bool) -> App {
    let mut app = logged_in(well_known(global_expressions));
    app.apply(gateway(GatewayEvent::Ready(Box::new(ready_with(
        prefs,
        other_everyone,
    )))));
    app
}

fn app() -> App {
    app_full(Some(PREFS.trim()), PLAIN, false)
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn gateway(event: GatewayEvent) -> CoreEvent {
    CoreEvent::Gateway(event)
}

fn dispatch(text: &str) -> GatewayEvent {
    let frame: Envelope = serde_json::from_str(text).expect("dispatch fixture");
    let name = frame.t.expect("dispatch name");
    GatewayEvent::from_dispatch(&name, frame.d.expect("d")).expect("dispatch")
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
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

/// The synced preferences written: through the settings queue (#1212), each with its base.
fn patches(effects: &[Effect]) -> Vec<String> {
    requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::WriteUserSettings {
                patch, prefs_base, ..
            } => {
                assert!(prefs_base.is_some(), "a synced write names its base");
                patch
                    .synced_preferences
                    .clone()
                    .map(Option::unwrap_or_default)
            }
            ApiRequest::PatchUserSettings(patch) => {
                assert!(
                    patch.synced_preferences.is_none(),
                    "the synced preferences go through the queue"
                );
                None
            }
            _ => None,
        })
        .collect()
}

fn patch_ids(effects: &[Effect]) -> Vec<EffectId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::WriteUserSettings { .. },
            } => Some(*id),
            _ => None,
        })
        .collect()
}

/// The answer to the queue's write in `effects`, carrying `settings`, then the end of the
/// queue's spacing: the next write may go at once.
fn answer(app: &mut App, effects: &[Effect], settings: &UserSettings) -> Vec<Effect> {
    let mut out = Vec::new();
    for req in requests(effects) {
        if let ApiRequest::WriteUserSettings { seq, .. } = req {
            out.extend(app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
                seq: *seq,
                settings: Box::new(settings.clone()),
            })));
        }
    }
    out.extend(fire(app, effects, Duration::from_millis(500)));
    out
}

fn saved_settings(effects: &[Effect]) -> Option<&AccountLocal> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveAccountLocal(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn settings_update(prefs: &SyncedPreferences) -> CoreEvent {
    gateway(GatewayEvent::UserSettingsUpdate(UserSettings::from(
        json!({"synced_preferences": prefs.encode()}),
    )))
}

fn ready_event(prefs: &SyncedPreferences) -> CoreEvent {
    gateway(GatewayEvent::Ready(Box::new(ready_with(
        Some(&prefs.encode()),
        PLAIN,
    ))))
}

fn sends(effects: &[Effect]) -> Vec<(Snowflake, SendMessageRequest)> {
    requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::SendRichMessage {
                channel_id,
                request,
            } => Some((*channel_id, (**request).clone())),
            _ => None,
        })
        .collect()
}

/// Fires every timer of `effects` with `after`, in order, collecting what they emit.
fn fire(app: &mut App, effects: &[Effect], after: Duration) -> Vec<Effect> {
    let mut out = Vec::new();
    for (id, delay) in timers(effects) {
        if delay == after {
            out.extend(app.apply(CoreEvent::Timer(id)));
        }
    }
    out
}

fn custom(id: Snowflake, name: &str) -> EmojiRef {
    EmojiRef::Custom {
        id,
        name: name.to_owned(),
        animated: false,
    }
}

fn pick(emoji: EmojiRef, target: PickTarget) -> CoreEvent {
    user(UserAction::PickEmoji {
        target,
        emoji,
        keep_open: false,
    })
}

fn select(app: &mut App, channel: Snowflake) {
    app.apply(user(UserAction::SelectChannel(channel)));
}

fn section_ids(model: &EmojiPickerModel) -> Vec<String> {
    model
        .sections
        .iter()
        .map(|section| section.id.clone())
        .collect()
}

fn own_message(id: u64, channel: Snowflake, content: &str) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.0.to_string(),
        "author": {"id": ME.0.to_string(), "username": "charles", "discriminator": "0000"},
        "content": content,
        "timestamp": "2026-11-12T10:00:00Z",
        "edited_timestamp": null,
        "type": 0,
        "flags": 0,
        "mentions": [],
        "attachments": [],
        "embeds": [],
        "pinned": false,
        "mention_everyone": false,
        "tts": false
    }))
    .expect("message")
}

fn snapshot_of(encoded: &str) -> SyncedPreferences {
    SyncedPreferences::decode(encoded).expect("snapshot")
}

#[test]
fn guild_emojis_from_ready_and_update_events() {
    let mut app = app();
    let expressions = &app.chat.expressions;
    let home: Vec<Snowflake> = expressions.guild_emojis[&HOME]
        .iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(home, vec![HOME_EMOJI, HOME_EMOJI_NEWER]);
    assert_eq!(expressions.guild_emojis[&OTHER].len(), 1);
    assert_eq!(expressions.guild_stickers[&HOME][0].id, HOME_STICKER);

    // The update events replace the whole list (fixtures shaped as the server sends them).
    let update = dispatch(GUILD_EMOJIS_UPDATE);
    let GatewayEvent::GuildEmojisUpdate { guild_id, emojis } = &update else {
        panic!("not an emoji update: {update:?}");
    };
    let (guild_id, emojis) = (*guild_id, emojis.clone());
    app.apply(gateway(update));
    assert_eq!(app.chat.expressions.guild_emojis[&guild_id], emojis);

    let update = dispatch(GUILD_STICKERS_UPDATE);
    let GatewayEvent::GuildStickersUpdate { guild_id, stickers } = &update else {
        panic!("not a sticker update: {update:?}");
    };
    let (guild_id, stickers) = (*guild_id, stickers.clone());
    app.apply(gateway(update));
    assert_eq!(app.chat.expressions.guild_stickers[&guild_id], stickers);

    // An emptied list is empty; the REST answer replaces it too.
    app.apply(gateway(GatewayEvent::GuildEmojisUpdate {
        guild_id: HOME,
        emojis: Vec::new(),
    }));
    assert!(app.chat.expressions.guild_emojis[&HOME].is_empty());
    let emoji: GuildEmoji =
        serde_json::from_value(json!({"id": "5", "name": "x", "animated": false})).expect("emoji");
    app.apply(CoreEvent::Api(ApiResult::GuildEmojis {
        guild_id: HOME,
        emojis: vec![emoji.clone()],
    }));
    assert_eq!(app.chat.expressions.guild_emojis[&HOME], vec![emoji]);

    // A guild left is forgotten; an outage keeps what was known.
    app.apply(gateway(GatewayEvent::GuildDelete {
        id: OTHER,
        unavailable: true,
    }));
    assert!(app.chat.expressions.guild_emojis.contains_key(&OTHER));
    app.apply(gateway(GatewayEvent::GuildDelete {
        id: OTHER,
        unavailable: false,
    }));
    assert!(!app.chat.expressions.guild_emojis.contains_key(&OTHER));
}

#[test]
fn picker_sections_order() {
    let mut app = app_full(None, PLAIN | USE_EXTERNAL_EMOJIS, true);
    app.apply(user(UserAction::ToggleFavoriteEmoji(EmojiRef::Unicode(
        "🔥".to_owned(),
    ))));
    select(&mut app, OTHER_TEXT);
    app.apply(pick(
        EmojiRef::Unicode("👍".to_owned()),
        PickTarget::Composer {
            channel_id: OTHER_TEXT,
        },
    ));

    // In `OTHER`: its own emoji first, then the rail's order; then the eight categories.
    let model = emoji_picker(
        &app,
        "",
        &PickerFilter {
            channel_id: Some(OTHER_TEXT),
        },
    );
    assert_eq!(
        section_ids(&model),
        vec![
            "favorites",
            "frequently-used",
            &OTHER.0.to_string(),
            &HOME.0.to_string(),
            "people",
            "nature",
            "food",
            "activity",
            "travel",
            "objects",
            "symbols",
            "flags",
        ]
    );
    assert_eq!(model.sections[0].label, "Favorited");
    assert_eq!(model.sections[0].icon, SectionIcon::Favorites);
    assert_eq!(model.sections[1].label, "Frequently used");
    assert_eq!(model.sections[2].icon, SectionIcon::Guild(OTHER));
    assert_eq!(model.sections[2].label, "Other");
    assert_eq!(model.sections[4].label, "People");
    assert_eq!(model.locked_count, 0);
    // A guild's emoji newest first.
    let home: Vec<&EmojiRef> = model.sections[3]
        .items
        .iter()
        .map(|cell| &cell.emoji)
        .collect();
    assert_eq!(
        home,
        vec![
            &EmojiRef::Custom {
                id: HOME_EMOJI_NEWER,
                name: "partyblob".to_owned(),
                animated: true
            },
            &custom(HOME_EMOJI, "blobwave"),
        ]
    );

    // In `HOME` (rail order puts `HOME` first anyway), the skin tone applies to the cells.
    app.apply(user(UserAction::SetSkinTone(SkinTone::Medium)));
    let model = emoji_picker(
        &app,
        "",
        &PickerFilter {
            channel_id: Some(HOME_TEXT),
        },
    );
    assert_eq!(model.sections[2].id, HOME.0.to_string());
    let people = model
        .sections
        .iter()
        .find(|section| section.id == "people")
        .expect("people");
    assert!(
        people
            .items
            .iter()
            .any(|cell| cell.emoji == EmojiRef::Unicode("👍\u{1F3FD}".to_owned())),
        "toned thumbs up"
    );
}

#[test]
fn frequently_used_top_42() {
    let mut app = app();
    select(&mut app, HOME_TEXT);
    let people = flaxative_emoji::dataset().in_category(flaxative_emoji::Category::People);
    // 50 emoji, the later ones used more often.
    for (index, emoji) in people.iter().take(50).enumerate() {
        for _ in 0..=index {
            app.apply(pick(
                EmojiRef::Unicode(emoji.surrogates().to_owned()),
                PickTarget::Reaction {
                    channel_id: HOME_TEXT,
                    message_id: Snowflake(1),
                },
            ));
        }
    }
    let model = emoji_picker(
        &app,
        "",
        &PickerFilter {
            channel_id: Some(HOME_TEXT),
        },
    );
    let frequent = model
        .sections
        .iter()
        .find(|section| section.id == "frequently-used")
        .expect("frequently used");
    assert_eq!(frequent.items.len(), 42);
    assert_eq!(
        frequent.items[0].emoji,
        EmojiRef::Unicode(people[49].surrogates().to_owned())
    );
    assert_eq!(
        frequent.items[41].emoji,
        EmojiRef::Unicode(people[8].surrogates().to_owned())
    );
}

#[test]
fn external_emoji_locked_without_permission_or_premium() {
    let home = custom(HOME_EMOJI, "blobwave");
    let other = custom(OTHER_EMOJI, "otherblob");
    let unicode = EmojiRef::Unicode("👍".to_owned());

    // No USE_EXTERNAL_EMOJIS in `OTHER`.
    let app = app_full(None, PLAIN, true);
    assert_eq!(usable(&app, &unicode, Some(OTHER_TEXT)), Usability::Yes);
    assert_eq!(usable(&app, &other, Some(OTHER_TEXT)), Usability::Yes);
    assert_eq!(
        usable(&app, &home, Some(OTHER_TEXT)),
        Usability::NeedsPermission
    );
    let model = emoji_picker(
        &app,
        "",
        &PickerFilter {
            channel_id: Some(OTHER_TEXT),
        },
    );
    assert_eq!(model.locked_count, 2);
    assert_eq!(model.locked_guilds, vec![HOME]);
    assert!(!section_ids(&model).contains(&HOME.0.to_string()));

    // The permission, but no global expressions (premium).
    let app = app_full(None, PLAIN | USE_EXTERNAL_EMOJIS, false);
    assert_eq!(
        usable(&app, &home, Some(OTHER_TEXT)),
        Usability::NeedsPremium
    );
    assert_eq!(usable(&app, &home, Some(HOME_TEXT)), Usability::Yes);
    // In a DM every custom emoji needs premium.
    assert_eq!(usable(&app, &home, Some(DM)), Usability::NeedsPremium);
    assert_eq!(usable(&app, &unicode, Some(DM)), Usability::Yes);

    // Both.
    let app = app_full(None, PLAIN | USE_EXTERNAL_EMOJIS, true);
    assert_eq!(usable(&app, &home, Some(OTHER_TEXT)), Usability::Yes);
    assert_eq!(usable(&app, &home, Some(DM)), Usability::Yes);

    // Stickers follow USE_EXTERNAL_STICKERS the same way.
    let app = app_full(None, PLAIN | USE_EXTERNAL_EMOJIS, true);
    let model = sticker_picker(&app, Some(OTHER_TEXT));
    assert_eq!(model.locked_count, 1);
    assert!(model.sections.is_empty());
    let app = app_full(None, PLAIN | USE_EXTERNAL_STICKERS, true);
    let model = sticker_picker(&app, Some(OTHER_TEXT));
    assert_eq!(model.locked_count, 0);
    assert_eq!(model.sections[0].guild_id, HOME);
}

#[test]
fn quick_reactions_rank_favorites_and_filter_by_channel() {
    let mut app = app_full(None, PLAIN, false);
    let favorite = custom(OTHER_EMOJI, "otherblob");
    let unavailable = custom(HOME_EMOJI, "blobwave");
    let favorite_key = app.chat.expressions.emoji_key(&favorite);
    let unavailable_key = app.chat.expressions.emoji_key(&unavailable);
    app.chat.expressions.favorite_emojis = vec![favorite_key];
    app.chat.expressions.frecency = Frecency::load(
        [(unavailable_key, (1, 1_000_000))].into_iter().collect(),
        1_000_000,
    );

    let quick = quick_reactions(&app, Some(OTHER_TEXT), 4);
    assert_eq!(quick.first(), Some(&favorite));
    assert!(!quick.contains(&unavailable));
}

#[test]
fn availability_finds_emoji_owner_in_guild_record_when_expression_cache_is_missing() {
    let mut app = app_full(None, PLAIN, false);
    let emoji = custom(HOME_EMOJI, "blobwave");
    // READY's top-level emoji list populates Expressions, not GuildRecord.guild.
    // A later GUILD_UPDATE can carry the guild object with its emoji list instead.
    let mut guild = app.guilds.by_id[&HOME].guild.clone();
    guild.emojis = app
        .chat
        .expressions
        .guild_emojis
        .remove(&HOME)
        .expect("READY expression cache");
    app.apply(gateway(GatewayEvent::GuildUpdate(Box::new(guild))));
    assert_eq!(app.chat.expressions.emoji_guild(HOME_EMOJI), None);
    assert!(
        app.guilds.by_id[&HOME]
            .guild
            .emojis
            .iter()
            .any(|known| known.id == HOME_EMOJI)
    );
    assert_eq!(usable(&app, &emoji, Some(HOME_TEXT)), Usability::Yes);
}

#[test]
fn search_merges_unicode_and_custom() {
    let mut app = app_full(None, PLAIN, false);
    app.apply(gateway(GatewayEvent::GuildEmojisUpdate {
        guild_id: HOME,
        emojis: vec![
            serde_json::from_value(json!({"id": "11", "name": "fire_blob", "animated": false}))
                .expect("emoji"),
            serde_json::from_value(json!({"id": "12", "name": "fire", "animated": false}))
                .expect("emoji"),
        ],
    }));
    let model = emoji_picker(
        &app,
        "fire",
        &PickerFilter {
            channel_id: Some(HOME_TEXT),
        },
    );
    assert_eq!(model.sections.len(), 1);
    assert_eq!(model.sections[0].icon, SectionIcon::Search);
    let items = &model.sections[0].items;
    // Exact names first (the Unicode 🔥 and the custom `fire`), then the prefix match.
    let position = |emoji: &EmojiRef| items.iter().position(|cell| cell.emoji == *emoji);
    let unicode = position(&EmojiRef::Unicode("🔥".to_owned())).expect("🔥");
    let exact = position(&custom(Snowflake(12), "fire")).expect("custom fire");
    let prefix = position(&custom(Snowflake(11), "fire_blob")).expect("fire_blob");
    assert!(unicode < prefix && exact < prefix, "{items:?}");

    // Emoji of `OTHER` cannot be used in `HOME` without premium: not in the results.
    let model = emoji_picker(
        &app,
        "otherblob",
        &PickerFilter {
            channel_id: Some(HOME_TEXT),
        },
    );
    assert!(model.sections[0].items.is_empty());
}

#[test]
fn frecency_recorded_on_send_react_pick() {
    let mut app = app();
    select(&mut app, HOME_TEXT);
    let before = |app: &App, key: &str| {
        app.chat
            .expressions
            .frecency
            .entries()
            .get(key)
            .map_or(0, |entry| entry.0)
    };
    let tada = before(&app, "unicode:tada");
    let blob = format!("custom:{}:{}", HOME.0, HOME_EMOJI.0);

    // Picked into the composer: counted, and inserted in the draft.
    app.apply(pick(
        custom(HOME_EMOJI, "blobwave"),
        PickTarget::Composer {
            channel_id: HOME_TEXT,
        },
    ));
    assert_eq!(before(&app, &blob), 1);
    assert_eq!(app.chat.composer.by_channel[&HOME_TEXT].text, ":blobwave:");

    // As a reaction.
    app.apply(pick(
        EmojiRef::Unicode("🎉".to_owned()),
        PickTarget::Reaction {
            channel_id: HOME_TEXT,
            message_id: Snowflake(1),
        },
    ));
    assert_eq!(before(&app, "unicode:tada"), tada + 1);

    // Sent: the picked emoji is not counted twice; the typed ones are.
    let content = format!("hi <:blobwave:{}> 🎉🎉 👍🏽 1️⃣", HOME_EMOJI.0);
    app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce: "1".to_owned(),
        message: Box::new(own_message(1_554_400_000_000_000_000, HOME_TEXT, &content)),
    }));
    assert_eq!(before(&app, &blob), 1);
    assert_eq!(before(&app, "unicode:tada"), tada + 3);
    assert_eq!(before(&app, "unicode:thumbsup"), 1);
    assert_eq!(before(&app, "unicode:one"), 1);

    // A message sent with files counts too; the composer pick was used up.
    app.apply(CoreEvent::Upload(UploadEvent::Done {
        nonce: "2".to_owned(),
        message: Box::new(own_message(1_554_400_000_000_000_001, HOME_TEXT, &content)),
    }));
    assert_eq!(before(&app, &blob), 2);

    // Someone else's message counts for nothing.
    let mut theirs = own_message(1_554_400_000_000_000_002, HOME_TEXT, "🎉");
    theirs.author.id = Snowflake(42);
    app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce: "3".to_owned(),
        message: Box::new(theirs),
    }));
    assert_eq!(before(&app, "unicode:tada"), tada + 5);

    // Sticker and saved media picks have their own frecency.
    app.apply(user(UserAction::PickSticker {
        channel_id: HOME_TEXT,
        sticker_id: HOME_STICKER,
    }));
    let sticker_key = format!("{}:{}", HOME.0, HOME_STICKER.0);
    assert_eq!(
        app.chat.expressions.sticker_frecency.entries()[&sticker_key].0,
        1
    );
}

#[test]
fn prefs_written_debounced_1500ms() {
    let mut app = app();
    select(&mut app, HOME_TEXT);
    let first = app.apply(pick(
        EmojiRef::Unicode("🎉".to_owned()),
        PickTarget::Composer {
            channel_id: HOME_TEXT,
        },
    ));
    // One preferences write is scheduled (the composer also schedules its 400 ms draft save).
    let prefs_timers: Vec<_> = timers(&first)
        .into_iter()
        .filter(|(_, after)| *after == Duration::from_millis(1500))
        .collect();
    assert_eq!(prefs_timers.len(), 1, "{first:?}");
    assert!(patches(&first).is_empty());
    // Another change restarts the wait: the first timer writes nothing.
    let second = app.apply(user(UserAction::SetSkinTone(SkinTone::Dark)));
    assert!(fire(&mut app, &first, Duration::from_millis(1500)).is_empty());
    let written = fire(&mut app, &second, Duration::from_millis(1500));
    let first_write = patches(&written);
    assert_eq!(first_write.len(), 1, "{written:?}");
    let snapshot = snapshot_of(&first_write[0]);
    assert_eq!(snapshot.skin_tone, "\u{1F3FF}");
    assert!(snapshot.emoji_picker.usage.contains_key("unicode:tada"));
    // Written once: the timer again writes nothing.
    assert!(fire(&mut app, &second, Duration::from_millis(1500)).is_empty());

    // A change made while the write is on its way survives its echo (the answer and the
    // `USER_SETTINGS_UPDATE` carrying what was written).
    let third = app.apply(user(UserAction::SetSkinTone(SkinTone::Light)));
    let echo = UserSettings::from(json!({"synced_preferences": first_write[0]}));
    answer(&mut app, &written, &echo);
    app.apply(gateway(GatewayEvent::UserSettingsUpdate(echo)));
    assert_eq!(app.chat.expressions.skin_tone, SkinTone::Light);
    let third_write = fire(&mut app, &third, Duration::from_millis(1500));
    let written = patches(&third_write);
    assert_eq!(snapshot_of(&written[0]).skin_tone, "\u{1F3FB}");

    // The server re-encodes what it stores, so an echo need not be byte for byte what was
    // written (here another field differs): a change on its way survives it all the same,
    // and is written on top of it.
    let fourth = app.apply(user(UserAction::SetSkinTone(SkinTone::Dark)));
    let mut reencoded = snapshot_of(&written[0]);
    reencoded.sanitize_urls = !reencoded.sanitize_urls;
    let reencoded_settings = UserSettings::from(json!({"synced_preferences": reencoded.encode()}));
    app.apply(gateway(GatewayEvent::UserSettingsUpdate(
        reencoded_settings.clone(),
    )));
    answer(&mut app, &third_write, &reencoded_settings);
    assert_eq!(app.chat.expressions.skin_tone, SkinTone::Dark);
    let written = patches(&fire(&mut app, &fourth, Duration::from_millis(1500)));
    let snapshot = snapshot_of(&written[0]);
    assert_eq!(snapshot.skin_tone, "\u{1F3FF}");
    assert_eq!(snapshot.sanitize_urls, reencoded.sanitize_urls);
}

#[test]
fn prefs_from_other_client_replace_local() {
    let mut app = app();
    let base = snapshot_of(PREFS.trim());
    assert_eq!(
        SkinTone::from_modifier(&base.skin_tone).expect("tone"),
        app.chat.expressions.skin_tone
    );
    assert_eq!(
        app.chat.expressions.favorite_emojis,
        base.emoji_picker.favorite_emoji_ids
    );
    assert_eq!(
        app.chat.expressions.gifs.favorites.len(),
        base.favorite_gifs.entries.len()
    );

    // Local change, not written yet…
    let pending = app.apply(user(UserAction::SetSkinTone(SkinTone::Light)));
    // …then another device writes: its snapshot wins.
    let mut theirs = base.clone();
    theirs.skin_tone = "\u{1F3FE}".to_owned();
    theirs.emoji_picker.favorite_emoji_ids = vec!["unicode:smile".to_owned()];
    let mut usage = theirs.emoji_picker.usage.clone();
    usage.insert(
        "unicode:rocket".to_owned(),
        fluxer_proto::prefs::UsageStat {
            count: 4,
            last_used_ms: 1_700_000_000_000,
            ..Default::default()
        },
    );
    theirs.emoji_picker.usage = usage;
    let settings = UserSettings::from(json!({"synced_preferences": theirs.encode()}));
    app.apply(gateway(GatewayEvent::UserSettingsUpdate(settings)));
    assert_eq!(app.chat.expressions.skin_tone, SkinTone::MediumDark);
    assert_eq!(app.chat.expressions.favorite_emojis, vec!["unicode:smile"]);
    assert_eq!(
        app.chat.expressions.frecency.entries()["unicode:rocket"].0,
        4
    );
    // The local change is dropped: nothing is written over the newer snapshot.
    assert!(patches(&fire(&mut app, &pending, Duration::from_millis(1500))).is_empty());

    // Settings without the synced preferences say nothing about them: nothing changes.
    let base_before = app.chat.expressions.prefs.base.clone();
    app.apply(gateway(GatewayEvent::UserSettingsUpdate(
        UserSettings::from(json!({"theme": "dark"})),
    )));
    assert_eq!(app.chat.expressions.favorite_emojis, vec!["unicode:smile"]);
    assert_eq!(app.chat.expressions.prefs.base, base_before);
    let effects = app.apply(user(UserAction::SetSkinTone(SkinTone::Dark)));
    app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: EffectId(0),
        settings: Box::new(UserSettings::from(json!({"theme": "dark"}))),
    }));
    let written = patches(&fire(&mut app, &effects, Duration::from_millis(1500)));
    let snapshot = snapshot_of(&written[0]);
    assert_eq!(snapshot.skin_tone, "\u{1F3FF}");
    assert_eq!(
        snapshot.emoji_picker.favorite_emoji_ids,
        vec!["unicode:smile"]
    );

    // An unreadable snapshot is never written over.
    let settings = UserSettings::from(json!({"synced_preferences": "%%%not base64"}));
    app.apply(gateway(GatewayEvent::UserSettingsUpdate(settings)));
    let effects = app.apply(user(UserAction::SetSkinTone(SkinTone::Light)));
    assert!(timers(&effects).is_empty());
    assert_eq!(app.chat.expressions.skin_tone, SkinTone::Light);
}

/// A section header folds its section (`EmojiPicker.toggleCategory`, #414): the model marks it
/// collapsed, the fold is written to `emoji_picker.collapsed_category_ids`, and another
/// device's folds are taken in.
#[test]
fn emoji_sections_fold_and_sync() {
    let mut app = app();
    select(&mut app, HOME_TEXT);
    let model = |app: &App| {
        emoji_picker(
            app,
            "",
            &PickerFilter {
                channel_id: Some(HOME_TEXT),
            },
        )
    };
    let folded = |app: &App, id: &str| {
        model(app)
            .sections
            .iter()
            .find(|section| section.id == id)
            .is_some_and(|section| section.collapsed && !section.items.is_empty())
    };
    // The fixture's snapshot folds some sections already: they are taken in.
    let initial = app.chat.expressions.collapsed_emoji_sections.clone();
    for id in &initial {
        assert!(folded(&app, id) || model(&app).sections.iter().all(|s| s.id != *id));
    }
    let id = model(&app)
        .sections
        .iter()
        .map(|section| section.id.clone())
        .find(|id| !initial.contains(id))
        .expect("an unfolded section");
    let effects = app.apply(user(UserAction::ToggleEmojiSection(id.clone())));
    assert!(folded(&app, &id));
    let written = patches(&fire(&mut app, &effects, Duration::from_millis(1500)));
    assert_eq!(written.len(), 1);
    let snapshot = snapshot_of(&written[0]);
    let mut expected = initial.clone();
    expected.push(id.clone());
    assert_eq!(snapshot.emoji_picker.collapsed_category_ids, expected);
    // Unfolded again.
    app.apply(user(UserAction::ToggleEmojiSection(id.clone())));
    assert!(!folded(&app, &id));
    // Search results never fold.
    app.apply(user(UserAction::ToggleEmojiSection("search".to_owned())));
    assert_eq!(app.chat.expressions.collapsed_emoji_sections, initial);

    // Another device folded only this one.
    let mut prefs = snapshot.clone();
    prefs.emoji_picker.collapsed_category_ids = vec![id.clone()];
    app.apply(settings_update(&prefs));
    assert!(folded(&app, &id));
    assert_eq!(app.chat.expressions.collapsed_emoji_sections, vec![id]);
}

/// A sticker section's header folds it (`StickerPicker.toggleCategory`, #414): written to
/// `sticker_picker.collapsed_category_ids` (the emoji folds untouched), and another
/// device's folds are taken in.
#[test]
fn sticker_sections_fold_and_sync() {
    use flaxative_core::chat::expressions::{FREQUENT_STICKERS_SECTION, sticker_section_id};
    let mut app = app();
    select(&mut app, HOME_TEXT);
    let emoji_folds = app.chat.expressions.collapsed_emoji_sections.clone();
    let initial = app.chat.expressions.collapsed_sticker_sections.clone();
    let guild = sticker_section_id(Snowflake(1_554_245_914_976_059_392));
    assert_eq!(guild, "1554245914976059392");
    let effects = app.apply(user(UserAction::ToggleStickerSection(guild.clone())));
    assert!(
        app.chat
            .expressions
            .collapsed_sticker_sections
            .contains(&guild)
    );
    let model = flaxative_core::selectors::sticker_picker(&app, Some(HOME_TEXT));
    for section in &model.sections {
        assert_eq!(
            section.collapsed,
            sticker_section_id(section.guild_id) == guild
        );
    }
    let written = patches(&fire(&mut app, &effects, Duration::from_millis(1500)));
    assert_eq!(written.len(), 1);
    let snapshot = snapshot_of(&written[0]);
    let mut expected = initial.clone();
    expected.push(guild.clone());
    assert_eq!(snapshot.sticker_picker.collapsed_category_ids, expected);
    assert_eq!(snapshot.emoji_picker.collapsed_category_ids, emoji_folds);
    // Unfolded again; "search" never folds.
    app.apply(user(UserAction::ToggleStickerSection(guild.clone())));
    app.apply(user(UserAction::ToggleStickerSection("search".to_owned())));
    assert_eq!(app.chat.expressions.collapsed_sticker_sections, initial);

    // Another device folded the frequently used stickers.
    let mut prefs = snapshot.clone();
    prefs.sticker_picker.collapsed_category_ids = vec![FREQUENT_STICKERS_SECTION.to_owned()];
    app.apply(settings_update(&prefs));
    assert_eq!(
        app.chat.expressions.collapsed_sticker_sections,
        vec![FREQUENT_STICKERS_SECTION.to_owned()]
    );
    let model = flaxative_core::selectors::sticker_picker(&app, Some(HOME_TEXT));
    assert!(model.frequently_used_collapsed);
    assert!(model.sections.iter().all(|section| !section.collapsed));
}

#[test]
fn prefs_write_preserves_unparsed_fields() {
    let mut app = app();
    select(&mut app, HOME_TEXT);
    let effects = app.apply(user(UserAction::ToggleFavoriteEmoji(EmojiRef::Unicode(
        "🚀".to_owned(),
    ))));
    let written = patches(&fire(&mut app, &effects, Duration::from_millis(1500)));
    assert_eq!(written.len(), 1);

    // `to_bytes` of a snapshot just decoded is its bytes (`encode(decode(x)) == x`).
    let raw = |encoded: &str| -> Vec<u8> { snapshot_of(encoded).to_bytes() };
    let before = raw(PREFS.trim());
    let after = raw(&written[0]);
    let before_fields = wire::fields(&before).expect("fields");
    let after_fields = wire::fields(&after).expect("fields");
    // Every top-level field but `emoji_picker` (20) is byte for byte what it was, in place
    // (the unknown field 999 included).
    let others = |fields: &[wire::Field<'_>]| -> Vec<Vec<u8>> {
        fields
            .iter()
            .filter(|field| field.number != 20)
            .map(|field| field.bytes.to_vec())
            .collect()
    };
    assert_eq!(others(&before_fields), others(&after_fields));
    assert!(after_fields.iter().any(|field| field.number == 999));
    // Inside `emoji_picker`, the unknown field 9 survives, the favourite is added.
    let snapshot = snapshot_of(&written[0]);
    assert!(!snapshot.emoji_picker.unknown.is_empty());
    assert!(
        snapshot
            .emoji_picker
            .favorite_emoji_ids
            .contains(&"unicode:rocket".to_owned())
    );
    let base = snapshot_of(PREFS.trim());
    assert_eq!(snapshot.emoji_picker.usage, base.emoji_picker.usage);
}

#[test]
fn soundboard_favourites_sync() {
    let key = format!("{}:{}", HOME.0, 1_554_500_000_000_000_001_u64);
    let mut base = snapshot_of(PREFS.trim());
    base.soundboard_favorites = vec![key.clone()];
    let mut app = app_full(Some(&base.encode()), PLAIN, false);
    // Synced favourites replace the local ones.
    assert_eq!(app.voice.soundboard.favourites, vec![key.clone()]);

    // Starring one writes the list, debounced.
    let other_key = format!("default:{}", 77);
    let effects = app.apply(user(UserAction::ToggleFavouriteSound(other_key.clone())));
    let first_write = fire(&mut app, &effects, Duration::from_millis(1500));
    let written = patches(&first_write);
    assert_eq!(
        snapshot_of(&written[0]).soundboard_favorites,
        vec![key.clone(), other_key]
    );

    // A star survives every snapshot that leaves the favourites as they were: the echo of
    // the write on its way and another setting's update, both within the debounce. It is
    // then written on top of the newest snapshot.
    let third_key = format!("default:{}", 78);
    let pending = app.apply(user(UserAction::ToggleFavouriteSound(third_key.clone())));
    answer(
        &mut app,
        &first_write,
        &UserSettings::from(json!({"synced_preferences": written[0]})),
    );
    let mut unrelated = snapshot_of(&written[0]);
    unrelated.sanitize_urls = !unrelated.sanitize_urls;
    app.apply(gateway(GatewayEvent::UserSettingsUpdate(
        UserSettings::from(json!({"synced_preferences": unrelated.encode(), "theme": "light"})),
    )));
    let starred = vec![key.clone(), format!("default:{}", 77), third_key];
    assert_eq!(app.voice.soundboard.favourites, starred);
    let written = patches(&fire(&mut app, &pending, Duration::from_millis(1500)));
    assert_eq!(written.len(), 1);
    let snapshot = snapshot_of(&written[0]);
    assert_eq!(snapshot.soundboard_favorites, starred);
    assert_eq!(snapshot.sanitize_urls, unrelated.sanitize_urls);

    // Another device's list replaces this one.
    let mut theirs = base.clone();
    theirs.soundboard_favorites = Vec::new();
    app.apply(gateway(GatewayEvent::UserSettingsUpdate(
        UserSettings::from(json!({"synced_preferences": theirs.encode()})),
    )));
    assert!(app.voice.soundboard.favourites.is_empty());

    // Favourites kept locally before they were synced are written up once.
    let mut app = logged_in(well_known(false));
    app.apply(user(UserAction::ToggleFavouriteSound(key.clone())));
    let mut no_sounds = snapshot_of(PREFS.trim());
    no_sounds.soundboard_favorites = Vec::new();
    let effects = app.apply(gateway(GatewayEvent::Ready(Box::new(ready_with(
        Some(&no_sounds.encode()),
        PLAIN,
    )))));
    assert_eq!(app.voice.soundboard.favourites, vec![key.clone()]);
    let written = patches(&fire(&mut app, &effects, Duration::from_millis(1500)));
    assert_eq!(snapshot_of(&written[0]).soundboard_favorites, vec![key]);
}

#[test]
fn soundboard_favourites_cleared_elsewhere_stay_cleared() {
    let key = format!("{}:{}", HOME.0, 1_554_500_000_000_000_001_u64);
    let mut cleared = snapshot_of(PREFS.trim());
    cleared.soundboard_favorites = Vec::new();

    // A machine that starred a sound before the favourites were synced writes it up once,
    // and records in its settings file that the account now holds the list.
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    settings.soundboard.favourites = vec![key.clone()];
    let mut app = logged_in_from(settings);
    let effects = app.apply(ready_event(&cleared));
    let write = fire(&mut app, &effects, Duration::from_millis(1500));
    let written = patches(&write);
    assert_eq!(
        snapshot_of(&written[0]).soundboard_favorites,
        vec![key.clone()]
    );
    let answered = answer(
        &mut app,
        &write,
        &UserSettings::from(json!({"synced_preferences": written[0]})),
    );
    let file = saved_settings(&answered).expect("the settings file records the sync");
    assert!(file.soundboard.synced);
    assert_eq!(file.soundboard.favourites, vec![key.clone()]);

    // Another device clears the list: this one takes it, and so does its settings file.
    let effects = app.apply(settings_update(&cleared));
    assert!(app.voice.soundboard.favourites.is_empty());
    let file = saved_settings(&effects)
        .expect("the adopted favourites are saved")
        .clone();
    assert!(file.soundboard.favourites.is_empty());
    assert!(file.soundboard.synced);

    // After a restart nothing is written back.
    let mut app = logged_in_from(LocalSettings::join(
        app.machine.settings.clone().expect("loaded"),
        file.clone(),
    ));
    let effects = app.apply(ready_event(&cleared));
    assert!(patches(&fire(&mut app, &effects, Duration::from_millis(1500))).is_empty());
    assert!(app.voice.soundboard.favourites.is_empty());

    // A machine that was off while another device cleared the list: its stale list gives
    // way instead of coming back, and the file follows.
    let mut stale = file;
    stale.soundboard.favourites = vec![key];
    let mut app = logged_in_from(LocalSettings::join(
        app.machine.settings.clone().expect("loaded"),
        stale,
    ));
    let effects = app.apply(ready_event(&cleared));
    assert!(app.voice.soundboard.favourites.is_empty());
    assert!(saved_settings(&effects).is_some_and(|file| file.soundboard.favourites.is_empty()));
    assert!(patches(&fire(&mut app, &effects, Duration::from_millis(1500))).is_empty());
}

#[test]
fn prefs_failed_write_keeps_the_local_change() {
    let mut app = app();
    let rocket = EmojiRef::Unicode("🚀".to_owned());
    let effects = app.apply(user(UserAction::ToggleFavoriteEmoji(rocket.clone())));
    let written = fire(&mut app, &effects, Duration::from_millis(1500));
    let [id] = patch_ids(&written)[..] else {
        panic!("one write in {written:?}");
    };
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    // The queue's spacing after that send.
    fire(&mut app, &written, Duration::from_millis(500));
    // The next snapshot still holds what the account had: the star stays, and is written
    // on top of it.
    let unchanged = snapshot_of(PREFS.trim());
    let effects = app.apply(settings_update(&unchanged));
    let key = app.chat.expressions.emoji_key(&rocket);
    assert!(app.chat.expressions.favorite_emojis.contains(&key));
    let written = patches(&fire(&mut app, &effects, Duration::from_millis(1500)));
    assert_eq!(written.len(), 1);
    assert!(
        snapshot_of(&written[0])
            .emoji_picker
            .favorite_emoji_ids
            .contains(&key)
    );
}

#[test]
fn prefs_change_pending_survives_reidentify() {
    let mut app = app();
    let rocket = EmojiRef::Unicode("🚀".to_owned());
    let pending = app.apply(user(UserAction::ToggleFavoriteEmoji(rocket.clone())));
    // The gateway re-identifies within the debounce, with the same snapshot.
    let ready = app.apply(ready_event(&snapshot_of(PREFS.trim())));
    let key = app.chat.expressions.emoji_key(&rocket);
    assert!(app.chat.expressions.favorite_emojis.contains(&key));
    let mut written = patches(&fire(&mut app, &pending, Duration::from_millis(1500)));
    written.extend(patches(&fire(
        &mut app,
        &ready,
        Duration::from_millis(1500),
    )));
    assert_eq!(written.len(), 1);
    assert!(
        snapshot_of(&written[0])
            .emoji_picker
            .favorite_emoji_ids
            .contains(&key)
    );
}

fn gif(id: &str, slug: &str) -> Gif {
    serde_json::from_value(json!({
        "id": id, "slug": slug, "provider": "klipy", "title": "a gif",
        "url": format!("https://klipy.com/gifs/{slug}"),
        "src": format!("https://static.klipy.com/{id}.mp4"),
        "proxy_src": format!("https://media.example.invalid/{id}.mp4"),
        "width": 200, "height": 100, "media": {}
    }))
    .expect("gif")
}

#[test]
fn gif_search_debounce_and_max_wait() {
    let mut app = app();
    let first = app.apply(user(UserAction::GifSearch("c".to_owned())));
    let delays: Vec<Duration> = timers(&first).into_iter().map(|(_, after)| after).collect();
    assert_eq!(
        delays,
        vec![
            Duration::from_millis(350),
            Duration::from_millis(1000),
            Duration::from_millis(250),
            Duration::from_millis(900),
        ]
    );
    assert!(requests(&first).is_empty());
    // Typing on restarts the debounces, not the maximum waits.
    let second = app.apply(user(UserAction::GifSearch("ca".to_owned())));
    let delays: Vec<Duration> = timers(&second)
        .into_iter()
        .map(|(_, after)| after)
        .collect();
    assert_eq!(
        delays,
        vec![Duration::from_millis(350), Duration::from_millis(250)]
    );
    // The stale debounce does nothing; the maximum wait searches for what is typed now.
    assert!(fire(&mut app, &first, Duration::from_millis(350)).is_empty());
    let searched = fire(&mut app, &first, Duration::from_millis(1000));
    assert!(matches!(
        requests(&searched).as_slice(),
        [ApiRequest::SearchGifs { query, locale }] if query == "ca" && locale == "en-US"
    ));
    // The skeleton after 800 ms without an answer.
    let skeleton = timers(&searched);
    assert_eq!(skeleton[0].1, Duration::from_millis(800));
    assert!(!gif_picker(&app).loading_skeleton);
    app.apply(CoreEvent::Timer(skeleton[0].0));
    assert!(gif_picker(&app).loading_skeleton);
    // Searched once: the newer debounce now has nothing new to do but search again.
    let suggest = fire(&mut app, &second, Duration::from_millis(250));
    assert!(matches!(
        requests(&suggest).as_slice(),
        [ApiRequest::SuggestGifs { query, .. }] if query == "ca"
    ));

    // The answer for the query shown is taken; one for an older query is not.
    let gifs: Vec<Gif> = serde_json::from_str(GIFS_SEARCH).expect("gifs_search fixture");
    app.apply(CoreEvent::Api(ApiResult::GifSearchResults {
        query: "c".to_owned(),
        gifs: gifs.clone(),
    }));
    assert!(gif_picker(&app).results.is_empty());
    app.apply(CoreEvent::Api(ApiResult::GifSearchResults {
        query: "ca".to_owned(),
        gifs: gifs.clone(),
    }));
    let model = gif_picker(&app);
    assert_eq!(model.results, gifs);
    assert!(!model.loading_skeleton);
    assert_eq!(model.provider_name.as_deref(), Some("Klipy"));

    // The featured GIFs are fetched once per session.
    let effects = app.apply(user(UserAction::OpenGifView(GifView::Default)));
    assert!(matches!(
        requests(&effects).as_slice(),
        [ApiRequest::FetchGifsFeatured { .. }]
    ));
    let featured: GifFeatured = serde_json::from_str(GIFS_FEATURED).expect("featured fixture");
    app.apply(CoreEvent::Api(ApiResult::GifsFeatured(Box::new(
        featured.clone(),
    ))));
    app.apply(user(UserAction::OpenGifView(GifView::Trending)));
    let effects = app.apply(user(UserAction::OpenGifView(GifView::Default)));
    assert!(requests(&effects).is_empty());
    assert_eq!(gif_picker(&app).categories, featured.categories);
}

fn app_with_gifs() -> App {
    let mut app = app();
    select(&mut app, HOME_TEXT);
    app.apply(user(UserAction::GifSearch("cat".to_owned())));
    app.apply(CoreEvent::Api(ApiResult::GifSearchResults {
        query: "cat".to_owned(),
        gifs: vec![gif("g1", "cat-dance-g1"), gif("g2", "")],
    }));
    app
}

#[test]
fn gif_pick_autosend_or_append_with_shift() {
    let mut app = app_with_gifs();
    let effects = app.apply(user(UserAction::PickGif {
        channel_id: HOME_TEXT,
        gif_id: "g1".to_owned(),
        shift: false,
    }));
    let sent = sends(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, HOME_TEXT);
    assert_eq!(sent[0].1.content, "https://klipy.com/gifs/cat-dance-g1");
    assert!(!sent[0].1.nonce.is_empty());

    // Shift appends the URL to the draft.
    app.apply(user(UserAction::ComposerEdited {
        channel_id: HOME_TEXT,
        text: "look".to_owned(),
        cursor: 4,
    }));
    app.chat
        .composer
        .by_channel
        .entry(HOME_TEXT)
        .or_default()
        .text = "look".to_owned();
    let effects = app.apply(user(UserAction::PickGif {
        channel_id: HOME_TEXT,
        gif_id: "g1".to_owned(),
        shift: true,
    }));
    assert!(sends(&effects).is_empty());
    assert_eq!(
        app.chat.composer.by_channel[&HOME_TEXT].text,
        "look https://klipy.com/gifs/cat-dance-g1"
    );

    // With auto-send off, a plain pick appends too.
    app.apply(user(UserAction::SetChatSetting(
        flaxative_core::chat::ChatSettingChange::AutoSendGifs(false),
    )));
    app.chat.settings.auto_send_gifs = false;
    let effects = app.apply(user(UserAction::PickGif {
        channel_id: DM,
        gif_id: "g2".to_owned(),
        shift: false,
    }));
    assert!(sends(&effects).is_empty());
    assert_eq!(
        app.chat.composer.by_channel[&DM].text,
        "https://klipy.com/gifs/"
    );
}

#[test]
fn register_share_on_pick() {
    let mut app = app_with_gifs();
    let effects = app.apply(user(UserAction::PickGif {
        channel_id: HOME_TEXT,
        gif_id: "g1".to_owned(),
        shift: false,
    }));
    let shares: Vec<&ApiRequest> = requests(&effects)
        .into_iter()
        .filter(|req| matches!(req, ApiRequest::RegisterGifShare { .. }))
        .collect();
    assert!(
        matches!(
            shares.as_slice(),
            [ApiRequest::RegisterGifShare { id, query, locale }]
                if id == "cat-dance-g1" && query == "cat" && locale == "en-US"
        ),
        "{shares:?}"
    );
    // Without a slug, the id.
    let effects = app.apply(user(UserAction::PickGif {
        channel_id: HOME_TEXT,
        gif_id: "g2".to_owned(),
        shift: true,
    }));
    assert!(requests(&effects).iter().any(|req| matches!(
        req,
        ApiRequest::RegisterGifShare { id, .. } if id == "g2"
    )));

    // A favourite is picked by its URL; no share is registered for it.
    let favourite = GifRef {
        url: "https://klipy.com/gifs/fav".to_owned(),
        src: String::new(),
        proxy_src: "https://media.example.invalid/fav.mp4".to_owned(),
        width: 10,
        height: 10,
    };
    let effects = app.apply(user(UserAction::ToggleFavoriteGif(favourite.clone())));
    assert_eq!(gif_picker(&app).favorites.last(), Some(&favourite));
    let written = patches(&fire(&mut app, &effects, Duration::from_millis(1500)));
    assert!(
        snapshot_of(&written[0])
            .favorite_gifs
            .entries
            .iter()
            .any(|entry| entry.url == favourite.url)
    );
    let effects = app.apply(user(UserAction::PickGif {
        channel_id: HOME_TEXT,
        gif_id: favourite.url.clone(),
        shift: false,
    }));
    assert!(
        !requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::RegisterGifShare { .. }))
    );
    assert_eq!(sends(&effects)[0].1.content, favourite.url);
}

#[test]
fn sticker_alone_sends_or_pending_with_text() {
    let mut app = app();
    select(&mut app, HOME_TEXT);
    let effects = app.apply(user(UserAction::PickSticker {
        channel_id: HOME_TEXT,
        sticker_id: HOME_STICKER,
    }));
    let sent = sends(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.sticker_ids, vec![HOME_STICKER]);
    assert!(sent[0].1.content.is_empty());
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&HOME_TEXT)
            .is_none_or(|draft| draft.sticker.is_none())
    );

    // With text in the composer the sticker waits for the send.
    app.chat
        .composer
        .by_channel
        .entry(HOME_TEXT)
        .or_default()
        .text = "hello".to_owned();
    let effects = app.apply(user(UserAction::PickSticker {
        channel_id: HOME_TEXT,
        sticker_id: HOME_STICKER,
    }));
    assert!(sends(&effects).is_empty());
    let pending = app.chat.composer.by_channel[&HOME_TEXT]
        .sticker
        .clone()
        .expect("pending sticker");
    assert_eq!(pending.id, HOME_STICKER);
    assert_eq!(pending.name, "wave");

    // An unknown sticker, or one of another guild without the permission, is not sent.
    let effects = app.apply(user(UserAction::PickSticker {
        channel_id: OTHER_TEXT,
        sticker_id: HOME_STICKER,
    }));
    assert!(sends(&effects).is_empty());
    let effects = app.apply(user(UserAction::PickSticker {
        channel_id: HOME_TEXT,
        sticker_id: Snowflake(9),
    }));
    assert!(sends(&effects).is_empty());
}

/// A sticker, saved media or a GIF sent from the pickers goes through the messages outbox, as
/// the composer's sends do (`sendOptimisticMessage`): a pending row at once (with the sticker,
/// or the saved file), a failed row when the send fails, and Retry sends it again (#374).
#[test]
fn picker_sends_show_pending_and_failed() {
    use flaxative_core::messages::MessageState;
    let mut app = app();
    select(&mut app, HOME_TEXT);
    let send_id = |effects: &[Effect]| {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Api {
                    id,
                    req: ApiRequest::SendRichMessage { request, .. },
                } => Some((*id, request.nonce.clone())),
                _ => None,
            })
            .expect("a send")
    };
    let record = |app: &App, nonce: &str| {
        let id: Snowflake = nonce.parse().expect("the nonce is the provisional id");
        app.messages.by_channel[&HOME_TEXT].items[&id].clone()
    };

    // A sticker alone: pending, showing the sticker.
    let effects = app.apply(user(UserAction::PickSticker {
        channel_id: HOME_TEXT,
        sticker_id: HOME_STICKER,
    }));
    let (id, nonce) = send_id(&effects);
    let pending = record(&app, &nonce);
    assert_eq!(pending.state, MessageState::Pending);
    assert_eq!(pending.message.sticker_items.len(), 1);
    assert_eq!(pending.message.sticker_items[0].id, HOME_STICKER);
    assert_eq!(pending.message.sticker_items[0].name, "wave");
    // The send fails: the row turns failed, and Retry sends it again with its nonce.
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("connection reset".to_owned()),
    });
    assert_eq!(record(&app, &nonce).state, MessageState::Failed);
    let effects = app.apply(user(UserAction::RetrySend {
        nonce: nonce.clone(),
    }));
    let resent = sends(&effects);
    assert_eq!(resent.len(), 1);
    assert_eq!(resent[0].1.sticker_ids, vec![HOME_STICKER]);
    assert_eq!(resent[0].1.nonce, nonce);
    assert_eq!(record(&app, &nonce).state, MessageState::Pending);

    // Saved media: pending, showing its file.
    let memes: Vec<FavoriteMeme> = serde_json::from_str(MEMES).expect("memes fixture");
    app.apply(CoreEvent::Api(ApiResult::Memes(memes.clone())));
    let meme = &memes[0];
    let effects = app.apply(user(UserAction::PickMeme {
        channel_id: HOME_TEXT,
        meme_id: meme.id,
    }));
    let (_, nonce) = send_id(&effects);
    let pending = record(&app, &nonce);
    assert_eq!(pending.state, MessageState::Pending);
    assert_eq!(pending.message.attachments.len(), 1);
    assert_eq!(pending.message.attachments[0].id, meme.attachment_id);
    assert_eq!(pending.message.attachments[0].filename, meme.filename);
    assert_eq!(pending.message.attachments[0].size, meme.size);
}

#[test]
fn memes_events() {
    let mut app = logged_in(well_known(false));
    // They come with `READY` (`favorite_memes`), as the original reads them.
    let memes: Vec<FavoriteMeme> = serde_json::from_str(MEMES).expect("memes fixture");
    let mut ready = ready_json(None, PLAIN);
    ready["favorite_memes"] = serde_json::to_value(&memes).expect("memes");
    let ready: ReadyPayload = serde_json::from_value(ready).expect("ready");
    let effects = app.apply(gateway(GatewayEvent::Ready(Box::new(ready))));
    assert!(
        !requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::FetchMemes))
    );
    assert_eq!(app.chat.expressions.memes, memes);
    // The REST list replaces them too.
    app.apply(CoreEvent::Api(ApiResult::Memes(Vec::new())));
    assert!(app.chat.expressions.memes.is_empty());
    app.apply(CoreEvent::Api(ApiResult::Memes(memes.clone())));
    assert_eq!(app.chat.expressions.memes, memes);

    let create = dispatch(MEME_CREATE);
    let GatewayEvent::FavoriteMemeCreate(created) = &create else {
        panic!("not a meme create: {create:?}");
    };
    let created = (**created).clone();
    app.apply(gateway(create));
    // Known already (the fixtures describe the same item): replaced, not doubled.
    let count = |app: &App, id: Snowflake| {
        app.chat
            .expressions
            .memes
            .iter()
            .filter(|meme| meme.id == id)
            .count()
    };
    assert_eq!(count(&app, created.id), 1);
    assert!(app.chat.expressions.memes.contains(&created));
    // A new one goes first; an update replaces it in place.
    let mut fresh = created.clone();
    fresh.id = Snowflake(1_300_000_000_000_000_099);
    let before = app.chat.expressions.memes.len();
    app.apply(gateway(GatewayEvent::FavoriteMemeCreate(Box::new(
        fresh.clone(),
    ))));
    assert_eq!(app.chat.expressions.memes[0], fresh);
    assert_eq!(app.chat.expressions.memes.len(), before + 1);
    let mut renamed = fresh.clone();
    renamed.name = "renamed".to_owned();
    app.apply(gateway(GatewayEvent::FavoriteMemeUpdate(Box::new(
        renamed.clone(),
    ))));
    assert_eq!(app.chat.expressions.memes[0], renamed);
    assert_eq!(app.chat.expressions.memes.len(), before + 1);

    // Picking one sends it as `favorite_meme_id`; the most used comes first in the picker.
    let last = app.chat.expressions.memes.last().expect("a meme").id;
    let effects = app.apply(user(UserAction::PickMeme {
        channel_id: HOME_TEXT,
        meme_id: last,
    }));
    assert_eq!(sends(&effects)[0].1.favorite_meme_id, Some(last));
    assert_eq!(meme_picker(&app).memes[0].id, last);
    // An unknown one is not sent.
    let effects = app.apply(user(UserAction::PickMeme {
        channel_id: HOME_TEXT,
        meme_id: Snowflake(5),
    }));
    assert!(sends(&effects).is_empty());

    let delete = dispatch(MEME_DELETE);
    let GatewayEvent::FavoriteMemeDelete { meme_id } = &delete else {
        panic!("not a meme delete: {delete:?}");
    };
    let meme_id = *meme_id;
    app.apply(gateway(delete));
    assert_eq!(count(&app, meme_id), 0);
    app.apply(CoreEvent::Api(ApiResult::MemeDeleted { meme_id: fresh.id }));
    assert_eq!(count(&app, fresh.id), 0);
    app.apply(CoreEvent::Api(ApiResult::MemeSaved(Box::new(
        fresh.clone(),
    ))));
    assert_eq!(app.chat.expressions.memes[0], fresh);
}
