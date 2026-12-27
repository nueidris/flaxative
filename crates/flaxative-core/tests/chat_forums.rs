//! Forum and media channels (Text chat plan, Task 39; spec §18.2.1, §18.2.2, §18.4
//! "chat::forums"): the post list (pinned, active, "Older posts"), sort, layout and tag
//! filter, archived pages and search through `threads/search`, post data, forum unreads over
//! op 28, the new-post composer and the post actions.

use std::collections::BTreeMap;
use std::time::Duration;

use flaxative_core::AccountLocal;
use flaxative_core::chat::forums::{
    ArchivedFilter, FORUM_FILTERS_MAX, FORUM_UNREADS_REPLY_TIMEOUT, FORUM_UNREADS_SENDS_PER_WINDOW,
    FORUM_UNREADS_WINDOW, ForumComposerError, ForumFilters, ForumKind, ListState, PostPreview,
    SEARCH_DEBOUNCE, SearchBoxState, UnreadLabel,
};
use flaxative_core::chat::{
    Confirm, FileRef, FileSource, ForumAction, Held, UploadCommand, UploadEvent, UploadPath,
};
use flaxative_core::selectors::{forum_view, post_card};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    LocalSettings, PersistOp, PersistResult, TimerId, UserAction,
};
use fluxer_proto::gateway::{ForumUnreadRequest, RequestForumUnreads};
use fluxer_proto::models::{
    ArchivedThreads, ForumPostCreated, PostData, StartForumPost, ThreadSearchQuery,
    ThreadSearchResponse, ThreadSortBy,
};
use fluxer_proto::{
    Channel, ForumLayout, ForumSortOrder, GatewayEvent, LoginResponse, Message, Opcode,
    ReactionEmoji, Snowflake, WellKnown,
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
const THREAD_SEARCH: &str = include_str!("../../../fixtures/rest/thread_search.json");
const THREAD_SEARCH_NOT_READY: &str =
    include_str!("../../../fixtures/rest/thread_search_not_ready.json");
const POST_DATA: &str = include_str!("../../../fixtures/rest/post_data.json");
const FORUM_POST_CREATED: &str = include_str!("../../../fixtures/rest/forum_post_created.json");
const ARCHIVED_THREADS: &str = include_str!("../../../fixtures/rest/archived_threads.json");
const FORUM_UNREADS: &str = include_str!("../../../fixtures/gateway/forum_unreads.json");
const THREAD_CREATE_POST: &str =
    include_str!("../../../fixtures/gateway/thread_create_forum_post.json");

/// The `READY` guild with the `threads` key; the user owns it.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const CATEGORY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The forum and media fixtures' ids; the tests move them into `GUILD`.
const FORUM: Snowflake = Snowflake(1_569_950_000_000_000_001);
const MEDIA: Snowflake = Snowflake(1_569_950_000_000_000_002);
const TAG_BUG: Snowflake = Snowflake(1_569_950_000_000_000_101);
const TAG_FEATURE: Snowflake = Snowflake(1_569_950_000_000_000_102);
/// Moderated.
const TAG_NEWS: Snowflake = Snowflake(1_569_950_000_000_000_103);
/// The post of `forum_post_created.json` and `thread_create_forum_post.json`.
const CREATED_POST: Snowflake = Snowflake(1_569_950_000_000_000_201);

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

fn forum(action: ForumAction) -> CoreEvent {
    CoreEvent::User(UserAction::Forum(action))
}

/// A fixture channel moved into `GUILD`, under its category.
fn in_guild(json: &str) -> Channel {
    let mut value: Value = serde_json::from_str(json).expect("channel fixture");
    value["guild_id"] = json!(GUILD.to_string());
    value["parent_id"] = json!(CATEGORY.to_string());
    serde_json::from_value(value).expect("channel")
}

/// Logged in, `READY` received, the forum and media channels in the store.
fn app_with(forum_channel: Channel) -> App {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    logged_in(app, forum_channel)
}

/// [`app_with`] the plain forum, started from the local `settings` (the runtime's
/// `PersistResult::Loaded`), so its settings are saved.
fn loaded_app(settings: LocalSettings) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    let mut channel = in_guild(CHANNEL_FORUM);
    channel.default_sort_order = None;
    channel.default_forum_layout = None;
    channel.flags = 0;
    logged_in(app, channel)
}

fn logged_in(mut app: App, forum_channel: Channel) -> App {
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(gateway("READY", ready_d()));
    app.channels.by_id.insert(forum_channel.id, forum_channel);
    // The media fixture also has `REQUIRE_TAG` without any tag, which no post could pass;
    // the tests keep only `HIDE_MEDIA_DOWNLOAD_OPTIONS`.
    let mut media = in_guild(CHANNEL_MEDIA);
    media.flags = 1 << 15;
    app.channels.by_id.insert(media.id, media);
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app
}

/// The forum fixture as is: sort "Date posted", gallery, `REQUIRE_TAG`, three tags.
fn app() -> App {
    app_with(in_guild(CHANNEL_FORUM))
}

/// The forum with the original's defaults: no sort, no layout, no flags.
fn plain_app() -> App {
    let mut channel = in_guild(CHANNEL_FORUM);
    channel.default_sort_order = None;
    channel.default_forum_layout = None;
    channel.flags = 0;
    app_with(channel)
}

/// Makes the user an ordinary member of `GUILD`: `@everyone` has VIEW_CHANNEL,
/// SEND_MESSAGES, READ_MESSAGE_HISTORY and CONNECT, nothing else.
fn not_owner(app: &mut App) {
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    record.guild.owner_id = ADA;
}

struct Post {
    id: u64,
    last: Option<u64>,
    flags: u32,
    archived: bool,
    locked: bool,
    tags: Vec<Snowflake>,
    joined: bool,
    owner: Snowflake,
    parent: Snowflake,
}

impl Post {
    fn new(id: u64) -> Self {
        Self {
            id,
            last: None,
            flags: 0,
            archived: false,
            locked: false,
            tags: Vec::new(),
            joined: false,
            owner: ADA,
            parent: FORUM,
        }
    }

    fn json(&self) -> Value {
        let mut post = json!({
            "id": self.id.to_string(),
            "type": 11,
            "guild_id": GUILD.to_string(),
            "parent_id": self.parent.to_string(),
            "owner_id": self.owner.to_string(),
            "name": format!("Post {}", self.id),
            "last_message_id": self.last.map(|last| last.to_string()),
            "rate_limit_per_user": 0,
            "flags": self.flags,
            "thread_metadata": {
                "archived": self.archived,
                "auto_archive_duration": 4320,
                "archive_timestamp": format!("2026-11-{:02}T09:35:00.000Z", 1 + self.id % 28),
                "locked": self.locked,
                "create_timestamp": "2026-11-01T09:35:00.000Z"
            },
            "message_count": 4,
            "total_message_sent": 5,
            "member_count": 2,
            "applied_tags": self.tags.iter().map(ToString::to_string).collect::<Vec<_>>()
        });
        if self.joined {
            post["member"] = json!({
                "id": self.id.to_string(),
                "user_id": ME.to_string(),
                "join_timestamp": "2026-11-12T09:40:00.000Z",
                "flags": 2
            });
        }
        post
    }

    fn create(self, app: &mut App) -> Snowflake {
        app.apply(gateway("THREAD_CREATE", self.json()));
        Snowflake(self.id)
    }
}

fn select_forum(app: &mut App, id: Snowflake) -> Vec<Effect> {
    app.apply(user(UserAction::SelectChannel(id)))
}

/// Selects `id` with the "All" filter (#780): the original's list, which loads the archived
/// posts as the original does.
fn select_all(app: &mut App, id: Snowflake) -> Vec<Effect> {
    let mut effects = select_forum(app, id);
    effects.extend(app.apply(forum(ForumAction::SetArchivedFilter(ArchivedFilter::All))));
    effects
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

fn searches(effects: &[Effect]) -> Vec<(EffectId, ThreadSearchQuery)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::SearchThreads { query, .. },
            } => Some((*id, query.clone())),
            _ => None,
        })
        .collect()
}

fn post_data_requests(effects: &[Effect]) -> Vec<Vec<Snowflake>> {
    api_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::PostData { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect()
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

fn timer_of(effects: &[Effect], after: Duration) -> TimerId {
    timers(effects)
        .into_iter()
        .find(|(_, d)| *d == after)
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("a {after:?} timer in {effects:#?}"))
}

fn forum_unread_frames(effects: &[Effect]) -> Vec<RequestForumUnreads> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(frame) if frame.op == Opcode::RequestForumUnreads => {
                Some(serde_json::from_value(frame.d.clone().expect("d")).expect("op 28 payload"))
            }
            _ => None,
        })
        .collect()
}

fn search_results(json: &str) -> ThreadSearchResponse {
    let mut value: Value = serde_json::from_str(json).expect("search fixture");
    move_threads_into_guild(&mut value);
    serde_json::from_value(value).expect("search response")
}

/// The fixtures' threads live in another guild; the tests' forum is in `GUILD`.
fn move_threads_into_guild(value: &mut Value) {
    if let Some(threads) = value["threads"].as_array_mut() {
        for thread in threads {
            thread["guild_id"] = json!(GUILD.to_string());
        }
    }
}

fn answer_search(app: &mut App, query: ThreadSearchQuery, response: ThreadSearchResponse) {
    app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
        channel_id: FORUM,
        query,
        response,
    }));
}

fn page(ids: &[u64], has_more: bool, archived: bool) -> ThreadSearchResponse {
    let threads: Vec<Value> = ids
        .iter()
        .map(|id| {
            let mut post = Post::new(*id);
            post.archived = archived;
            post.json()
        })
        .collect();
    serde_json::from_value(json!({
        "threads": threads,
        "members": [],
        "has_more": has_more,
        "total_results": ids.len()
    }))
    .expect("search page")
}

fn section_posts(app: &App, id: Snowflake) -> Vec<(Option<String>, Vec<Snowflake>)> {
    forum_view(app, id)
        .sections
        .into_iter()
        .map(|section| (section.title, section.posts))
        .collect()
}

fn message(id: Snowflake, channel: Snowflake, author: Snowflake, extra: Value) -> Value {
    let mut message = json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "guild_id": GUILD.to_string(),
        "author": {"id": author.to_string(), "username": "ada", "discriminator": "0002",
                   "global_name": "Ada", "avatar": null, "flags": 0},
        "type": 0,
        "flags": 0,
        "content": "The first message of the post.",
        "timestamp": "2026-11-12T10:00:00.000Z",
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "embeds": [],
        "attachments": [],
        "stickers": []
    });
    if let (Some(target), Some(extra)) = (message.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            target.insert(key.clone(), value.clone());
        }
    }
    message
}

fn starter(id: Snowflake, extra: Value) -> Message {
    serde_json::from_value(message(id, id, ADA, extra)).expect("message")
}

fn post_data_with(entries: Vec<(Snowflake, Option<Message>)>) -> PostData {
    PostData {
        threads: entries
            .into_iter()
            .map(|(id, first_message)| {
                (
                    id,
                    fluxer_proto::models::PostDataEntry {
                        owner: None,
                        first_message,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>(),
    }
}

fn file(id: u64, name: &str, content_type: &str) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(format!("/tmp/{name}").into()),
        name: name.to_owned(),
        size: 1024,
        content_type: content_type.to_owned(),
    }
}

fn set_read_state(app: &mut App, channel: Snowflake, last: u64) {
    app.apply(gateway(
        "MESSAGE_ACK",
        json!({"channel_id": channel.to_string(), "message_id": last.to_string(), "mention_count": 0}),
    ));
}

// The post list ---------------------------------------------------------------------------

#[test]
fn active_posts_from_store_sorted_by_activity_and_creation() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let old_but_busy = Post {
        last: Some(9_000),
        ..Post::new(100)
    }
    .create(&mut app);
    let newer = Post::new(200).create(&mut app);
    let newest_quiet = Post {
        last: Some(250),
        ..Post::new(300)
    }
    .create(&mut app);
    // A thread of another channel is not a post of this forum.
    Post {
        parent: TEXT,
        ..Post::new(400)
    }
    .create(&mut app);

    // "Recently active" (the default without `default_sort_order`): last activity first.
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, vec![old_but_busy, newest_quiet, newer])]
    );
    // "Date posted": newest post first.
    app.apply(forum(ForumAction::SetSort(ForumSortOrder::CreationTime)));
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, vec![newest_quiet, newer, old_but_busy])]
    );
    let view = forum_view(&app, FORUM);
    assert_eq!(view.sort, ForumSortOrder::CreationTime);
    assert_eq!(view.kind, ForumKind::Forum);
    assert_eq!(
        view.guidelines.as_deref(),
        Some("One idea per post. Tag it so others can find it.")
    );
    assert!(view.can_post);
}

#[test]
fn pinned_first_then_active_then_older_posts() {
    let mut app = plain_app();
    select_all(&mut app, FORUM);
    let active = Post::new(500).create(&mut app);
    let pinned = Post {
        flags: 2,
        ..Post::new(100)
    }
    .create(&mut app);
    let archived = Post {
        archived: true,
        ..Post::new(900)
    }
    .create(&mut app);
    // An archived pinned post is no longer pinned on top.
    let archived_pinned = Post {
        archived: true,
        flags: 2,
        ..Post::new(800)
    }
    .create(&mut app);
    assert_eq!(
        section_posts(&app, FORUM),
        vec![
            (None, vec![pinned, active]),
            (
                Some("Older posts".to_owned()),
                vec![archived, archived_pinned]
            ),
        ]
    );
    assert!(post_card(&app, pinned).pinned);
    assert!(!post_card(&app, active).pinned);
}

#[test]
fn layout_default_list_media_always_grid() {
    let mut app = plain_app();
    let view = forum_view(&app, FORUM);
    assert_eq!(view.layout, ForumLayout::List, "DEFAULT is a list");
    assert!(view.layout_choice_visible);
    // The fixture asks for a gallery.
    let app2 = self::app();
    assert_eq!(forum_view(&app2, FORUM).layout, ForumLayout::Grid);
    // Media channels: always a gallery, no "View as".
    let media = forum_view(&app, MEDIA);
    assert_eq!(media.kind, ForumKind::Media);
    assert_eq!(media.layout, ForumLayout::Grid);
    assert!(!media.layout_choice_visible);
    select_forum(&mut app, MEDIA);
    app.apply(forum(ForumAction::SetLayout(ForumLayout::List)));
    assert_eq!(forum_view(&app, MEDIA).layout, ForumLayout::Grid);
}

#[test]
fn sort_and_layout_override_per_forum() {
    let mut app = app();
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::SetLayout(ForumLayout::List)));
    app.apply(forum(ForumAction::SetSort(ForumSortOrder::LatestActivity)));
    let view = forum_view(&app, FORUM);
    assert_eq!(view.layout, ForumLayout::List);
    assert_eq!(view.sort, ForumSortOrder::LatestActivity);
    // The media channel keeps its own defaults.
    assert_eq!(forum_view(&app, MEDIA).sort, ForumSortOrder::LatestActivity);
    select_forum(&mut app, MEDIA);
    app.apply(forum(ForumAction::SetSort(ForumSortOrder::CreationTime)));
    assert_eq!(forum_view(&app, MEDIA).sort, ForumSortOrder::CreationTime);
    // Overrides last for the session: away and back, and across a new READY.
    select_forum(&mut app, TEXT);
    app.apply(gateway("READY", ready_d()));
    // `READY` replaces the channels; the forum comes back with it on the server.
    let channel = in_guild(CHANNEL_FORUM);
    app.channels.by_id.insert(channel.id, channel);
    assert_eq!(forum_view(&app, FORUM).layout, ForumLayout::List);
    assert_eq!(forum_view(&app, FORUM).sort, ForumSortOrder::LatestActivity);
}

#[test]
fn tag_filter_match_some_and_all() {
    let mut app = plain_app();
    select_all(&mut app, FORUM);
    let bug = Post {
        tags: vec![TAG_BUG],
        ..Post::new(100)
    }
    .create(&mut app);
    let both = Post {
        tags: vec![TAG_BUG, TAG_FEATURE],
        ..Post::new(200)
    }
    .create(&mut app);
    let feature = Post {
        tags: vec![TAG_FEATURE],
        ..Post::new(300)
    }
    .create(&mut app);
    let none = Post::new(400).create(&mut app);

    app.apply(forum(ForumAction::ToggleTag(TAG_BUG)));
    assert_eq!(section_posts(&app, FORUM), vec![(None, vec![both, bug])]);
    let effects = app.apply(forum(ForumAction::ToggleTag(TAG_FEATURE)));
    // `match_some`: either tag.
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, vec![feature, both, bug])]
    );
    // The archived list is asked again with the tags.
    let (_, query) = searches(&effects).pop().expect("archived page again");
    assert_eq!(query.tags, vec![TAG_BUG, TAG_FEATURE]);
    let pills: Vec<(Snowflake, bool)> = forum_view(&app, FORUM)
        .tags
        .iter()
        .map(|pill| (pill.tag.id, pill.selected))
        .collect();
    assert_eq!(
        pills,
        vec![(TAG_BUG, true), (TAG_FEATURE, true), (TAG_NEWS, false)]
    );
    app.apply(forum(ForumAction::ClearTags));
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, vec![none, feature, both, bug])]
    );

    // `match_all`: every selected tag.
    let mut channel = app.channels.by_id[&FORUM].clone();
    channel.default_tag_setting = Some(fluxer_proto::ForumTagSetting::MatchAll);
    app.channels.by_id.insert(FORUM, channel);
    app.apply(forum(ForumAction::ToggleTag(TAG_BUG)));
    app.apply(forum(ForumAction::ToggleTag(TAG_FEATURE)));
    assert_eq!(section_posts(&app, FORUM), vec![(None, vec![both])]);
}

// Archived pages and search -------------------------------------------------------------

#[test]
fn archived_loaded_by_search_offset_25() {
    let mut app = app();
    let effects = select_all(&mut app, FORUM);
    let (_, first) = searches(&effects).pop().expect("the first archived page");
    assert_eq!(first.archived, Some(true));
    assert_eq!(first.name, None);
    assert_eq!(
        first.sort_by,
        ThreadSortBy::CreationTime,
        "the forum's sort"
    );
    assert_eq!(first.limit, 25);
    assert_eq!(first.offset, 0);
    assert_eq!(forum_view(&app, FORUM).state, ListState::Loading);
    // Asked once.
    let effects = app.apply(forum(ForumAction::SetLayout(ForumLayout::List)));
    assert!(searches(&effects).is_empty());

    let ids: Vec<u64> = (1_000..1_025).collect();
    answer_search(&mut app, first, page(&ids, true, true));
    let view = forum_view(&app, FORUM);
    assert_eq!(view.state, ListState::Ready);
    assert!(view.can_load_older);
    assert_eq!(view.sections.len(), 1);
    assert_eq!(view.sections[0].title.as_deref(), Some("Older posts"));
    assert_eq!(view.sections[0].posts.len(), 25);
    // The posts are in the thread store, so they open without a fetch.
    assert!(app.chat.threads.by_id.contains_key(&Snowflake(1_000)));

    let effects = app.apply(forum(ForumAction::LoadOlder));
    let (_, second) = searches(&effects).pop().expect("the next page");
    assert_eq!(second.offset, 25);
    answer_search(&mut app, second, page(&[2_000], false, true));
    let view = forum_view(&app, FORUM);
    assert!(!view.can_load_older);
    assert_eq!(view.sections[0].posts.len(), 26);
    // Nothing more to load.
    let effects = app.apply(forum(ForumAction::LoadOlder));
    assert!(searches(&effects).is_empty());
}

#[test]
fn search_debounced_300ms_relevance() {
    let mut app = app();
    select_forum(&mut app, FORUM);
    let effects = app.apply(forum(ForumAction::Search("drag".to_owned())));
    assert!(searches(&effects).is_empty(), "debounced");
    let first_timer = timer_of(&effects, SEARCH_DEBOUNCE);
    assert_eq!(SEARCH_DEBOUNCE, Duration::from_millis(300));
    let effects = app.apply(forum(ForumAction::Search("drag and".to_owned())));
    let timer = timer_of(&effects, SEARCH_DEBOUNCE);
    // The first timer is stale.
    let effects = app.apply(CoreEvent::Timer(first_timer));
    assert!(searches(&effects).is_empty());
    assert_eq!(
        forum_view(&app, FORUM).search.state,
        SearchBoxState::Searching
    );
    let effects = app.apply(CoreEvent::Timer(timer));
    let (_, query) = searches(&effects).pop().expect("the search");
    assert_eq!(query.name.as_deref(), Some("drag and"));
    assert_eq!(query.sort_by, ThreadSortBy::Relevance);
    assert_eq!(query.archived, None);
    assert_eq!(query.offset, 0);

    answer_search(&mut app, query, search_results(THREAD_SEARCH));
    let view = forum_view(&app, FORUM);
    assert_eq!(view.search.query, "drag and");
    assert_eq!(view.search.state, SearchBoxState::Done);
    assert_eq!(view.search.count, 27);
    // Only the results, no sections of their own.
    assert_eq!(
        view.sections
            .iter()
            .map(|section| (section.title.clone(), section.posts.clone()))
            .collect::<Vec<_>>(),
        vec![(
            None,
            vec![CREATED_POST, Snowflake(1_569_950_000_000_000_202)]
        )]
    );
    // The first messages came with them: no post data needed.
    let card = post_card(&app, CREATED_POST);
    assert_eq!(
        card.preview,
        PostPreview::Text(
            "It would be great to drag a message into another channel to forward it.".to_owned()
        )
    );
    // Empty search results.
    let effects = app.apply(forum(ForumAction::Search("zzz".to_owned())));
    let effects = app.apply(CoreEvent::Timer(timer_of(&effects, SEARCH_DEBOUNCE)));
    let (_, query) = searches(&effects).pop().expect("the search");
    answer_search(&mut app, query, page(&[], false, false));
    let view = forum_view(&app, FORUM);
    assert_eq!(view.state, ListState::EmptySearch);
    assert_eq!(view.search.count, 0);
    app.apply(forum(ForumAction::ClearSearch));
    assert_eq!(forum_view(&app, FORUM).search.state, SearchBoxState::Idle);
    assert_eq!(forum_view(&app, FORUM).search.query, "");
}

#[test]
fn not_ready_202_retries_after() {
    let mut app = app();
    let effects = select_all(&mut app, FORUM);
    let (_, query) = searches(&effects).pop().expect("archived page");
    let not_ready: ThreadSearchResponse =
        serde_json::from_str(THREAD_SEARCH_NOT_READY).expect("202 fixture");
    let effects = {
        app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
            channel_id: FORUM,
            query: query.clone(),
            response: not_ready.clone(),
        }))
    };
    assert_eq!(forum_view(&app, FORUM).state, ListState::Indexing);
    // `retry_after` 2 s, the first attempt.
    let retry = timer_of(&effects, Duration::from_secs(2));
    let effects = app.apply(CoreEvent::Timer(retry));
    let (_, again) = searches(&effects).pop().expect("asked again");
    assert_eq!(again, query);
    // The second 202 waits twice as long.
    let effects = app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
        channel_id: FORUM,
        query: again.clone(),
        response: not_ready.clone(),
    }));
    timer_of(&effects, Duration::from_secs(4));
    // After the sixth attempt the list fails.
    let mut effects = effects;
    for _ in 0..5 {
        let retry = timers(&effects).last().expect("a retry timer").0;
        let asked = app.apply(CoreEvent::Timer(retry));
        let query = searches(&asked).pop().expect("asked again").1;
        effects = app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
            channel_id: FORUM,
            query: query.clone(),
            response: not_ready.clone(),
        }));
    }
    assert_eq!(forum_view(&app, FORUM).state, ListState::Failed);
    // "Try again" starts over.
    let effects = app.apply(forum(ForumAction::Retry));
    assert_eq!(searches(&effects).len(), 1);
    assert_eq!(forum_view(&app, FORUM).state, ListState::Loading);
}

#[test]
fn search_unavailable_falls_back_to_archived_public() {
    let mut app = app();
    let effects = select_all(&mut app, FORUM);
    let (id, _) = searches(&effects).pop().expect("archived page");
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 403,
            code: Some("FEATURE_TEMPORARILY_DISABLED".to_owned()),
            message: "Thread search is disabled".to_owned(),
        },
    });
    let fallback: Vec<_> = api_requests(&effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::ArchivedThreads {
                channel_id,
                kind,
                before,
                limit,
            } => Some((*channel_id, *kind, *before, *limit)),
            _ => None,
        })
        .collect();
    // Text chat spec §18.2.1: the fallback asks for 25 a page, the search's page (#454).
    assert_eq!(
        fallback,
        vec![(FORUM, flaxative_core::chat::ArchivedKind::Public, None, 25)]
    );
    assert_eq!(
        forum_view(&app, FORUM).search.state,
        SearchBoxState::Unavailable
    );
    let mut value: Value = serde_json::from_str(ARCHIVED_THREADS).expect("archived fixture");
    move_threads_into_guild(&mut value);
    value["threads"][0]["parent_id"] = json!(FORUM.to_string());
    value["has_more"] = json!(true);
    let page: ArchivedThreads = serde_json::from_value(value).expect("archived page");
    app.apply(CoreEvent::Api(ApiResult::ArchivedThreads {
        channel_id: FORUM,
        kind: flaxative_core::chat::ArchivedKind::Public,
        page,
    }));
    let archived = Snowflake(1_569_950_000_000_000_401);
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(Some("Older posts".to_owned()), vec![archived])]
    );
    // The next page starts before the last post's archive time.
    let effects = app.apply(forum(ForumAction::LoadOlder));
    let before = api_requests(&effects)
        .into_iter()
        .find_map(|req| match req {
            ApiRequest::ArchivedThreads { before, .. } => Some(*before),
            _ => None,
        })
        .expect("the next page");
    assert!(matches!(
        before,
        Some(flaxative_core::chat::ArchivedBefore::Archived(_))
    ));
    // Searching does nothing now.
    let effects = app.apply(forum(ForumAction::Search("x".to_owned())));
    assert!(timers(&effects).is_empty());
}

// Post data and unreads -----------------------------------------------------------------

#[test]
fn post_data_requested_once_per_post_chunked_100() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let ids: Vec<Snowflake> = (1..=150).map(|n| Snowflake(10_000 + n)).collect();
    for id in &ids {
        Post::new(id.0).create(&mut app);
    }
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: ids.clone(),
    }));
    let batches = post_data_requests(&effects);
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0].len(), 100);
    assert_eq!(batches[1].len(), 50);
    assert_eq!(post_card(&app, ids[0]).preview, PostPreview::Loading);
    // Each post once.
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: ids[..10].to_vec(),
    }));
    assert!(post_data_requests(&effects).is_empty());

    // The answer: the fixture's shape, with a null first message.
    let data: PostData = serde_json::from_str(POST_DATA).expect("post data fixture");
    let known = Snowflake(1_569_950_000_000_000_202);
    let deleted = Snowflake(1_569_950_000_000_000_203);
    for id in [known, deleted] {
        Post::new(id.0).create(&mut app);
    }
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: vec![known, deleted],
    }));
    assert_eq!(post_data_requests(&effects), vec![vec![known, deleted]]);
    app.apply(CoreEvent::Api(ApiResult::PostData {
        forum_id: FORUM,
        data,
    }));
    let card = post_card(&app, known);
    assert_eq!(
        card.preview,
        PostPreview::Text("The composer is too bright at night.".to_owned())
    );
    assert_eq!(card.author.as_deref(), Some("maya"));
    assert_eq!(post_card(&app, deleted).preview, PostPreview::Deleted);

    // A failed request may be asked again.
    let retry = Snowflake(20_000);
    Post::new(retry.0).create(&mut app);
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: vec![retry],
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PostData { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("post data");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: vec![retry],
    }));
    assert_eq!(post_data_requests(&effects), vec![vec![retry]]);
}

#[test]
fn card_preview_deleted_starter() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let post = Post::new(CREATED_POST.0).create(&mut app);
    // The starter arrives with the post's MESSAGE_CREATE (its id is the post's).
    app.apply(gateway(
        "MESSAGE_CREATE",
        message(post, post, ADA, json!({})),
    ));
    assert_eq!(
        post_card(&app, post).preview,
        PostPreview::Text("The first message of the post.".to_owned())
    );
    // The author as the store names them.
    assert_eq!(
        post_card(&app, post).author,
        Some(flaxative_core::selectors::members::display_name(
            &app,
            ADA,
            Some(GUILD)
        ))
    );
    // A later message in the post is not the starter.
    app.apply(gateway(
        "MESSAGE_CREATE",
        message(
            Snowflake(CREATED_POST.0 + 5),
            post,
            ME,
            json!({"content": "a reply"}),
        ),
    ));
    assert_eq!(
        post_card(&app, post).preview,
        PostPreview::Text("The first message of the post.".to_owned())
    );
    app.apply(gateway(
        "MESSAGE_UPDATE",
        message(post, post, ADA, json!({"content": "Edited first message"})),
    ));
    assert_eq!(
        post_card(&app, post).preview,
        PostPreview::Text("Edited first message".to_owned())
    );
    app.apply(gateway(
        "MESSAGE_DELETE",
        json!({"id": post.to_string(), "channel_id": post.to_string(), "guild_id": GUILD.to_string()}),
    ));
    assert_eq!(post_card(&app, post).preview, PostPreview::Deleted);
}

#[test]
fn card_media_skips_spoiler_nsfw_expired() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let post = Post::new(CREATED_POST.0).create(&mut app);
    let attachment = |id: u64, name: &str, content_type: &str, extra: Value| {
        let mut value = json!({
            "id": id.to_string(),
            "filename": name,
            "content_type": content_type,
            "size": 100,
            "url": format!("https://media.example/{name}"),
            "proxy_url": format!("https://proxy.example/{name}"),
            "width": 640,
            "height": 480,
            "flags": 0
        });
        if let (Some(target), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            for (key, v) in extra {
                target.insert(key.clone(), v.clone());
            }
        }
        value
    };
    let starter_message = starter(
        post,
        json!({"attachments": [
            attachment(1, "notes.pdf", "application/pdf", json!({})),
            attachment(2, "spoiler.png", "image/png", json!({"flags": 8})),
            attachment(3, "nsfw.png", "image/png", json!({"nsfw": true})),
            attachment(4, "gone.png", "image/png", json!({"expired": true})),
            attachment(5, "clip.mp4", "video/mp4", json!({})),
            attachment(6, "later.png", "image/png", json!({}))
        ]}),
    );
    app.apply(CoreEvent::Api(ApiResult::PostData {
        forum_id: FORUM,
        data: post_data_with(vec![(post, Some(starter_message))]),
    }));
    let media = post_card(&app, post).media.expect("a media attachment");
    assert_eq!(media.attachment.filename, "clip.mp4");
    assert!(media.video);
    // Without any image or video: none.
    let other = Post::new(CREATED_POST.0 + 1).create(&mut app);
    app.apply(CoreEvent::Api(ApiResult::PostData {
        forum_id: FORUM,
        data: post_data_with(vec![(
            Snowflake(other.0),
            Some(starter(
                other,
                json!({"attachments": [attachment(7, "a.zip", "application/zip", json!({}))]}),
            )),
        )]),
    }));
    assert!(post_card(&app, other).media.is_none());
}

#[test]
fn forum_unreads_batches_40_rate_limited() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    // Six batches of posts the user is not in, each read up to a message.
    let ids: Vec<Snowflake> = (1..=240).map(|n| Snowflake(30_000 + n)).collect();
    for id in &ids {
        Post {
            last: Some(id.0 + 1_000_000),
            ..Post::new(id.0)
        }
        .create(&mut app);
        set_read_state(&mut app, *id, id.0 + 10);
    }
    // A post without a read marker is not asked about; nor is a joined post.
    let unread_never = Post::new(40_001).create(&mut app);
    let joined = Post {
        joined: true,
        ..Post::new(40_002)
    }
    .create(&mut app);
    set_read_state(&mut app, joined, 40_010);
    let mut visible = ids.clone();
    visible.extend([unread_never, joined]);
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: visible,
    }));
    let frames = forum_unread_frames(&effects);
    assert_eq!(frames.len(), FORUM_UNREADS_SENDS_PER_WINDOW);
    assert_eq!(FORUM_UNREADS_SENDS_PER_WINDOW, 4);
    for frame in &frames {
        assert_eq!(frame.guild_id, GUILD);
        assert_eq!(frame.channel_id, FORUM);
        assert_eq!(frame.threads.len(), 40);
    }
    assert_eq!(
        frames[0].threads[0],
        ForumUnreadRequest {
            thread_id: ids[0],
            ack_message_id: Some(Snowflake(ids[0].0 + 10)),
        }
    );
    let asked: Vec<Snowflake> = frames
        .iter()
        .flat_map(|frame| frame.threads.iter().map(|entry| entry.thread_id))
        .collect();
    assert!(!asked.contains(&unread_never));
    assert!(!asked.contains(&joined));
    // The window frees a slot 5 s after a send: the rest goes then.
    let slot = timer_of(&effects, FORUM_UNREADS_WINDOW);
    assert_eq!(FORUM_UNREADS_WINDOW, Duration::from_secs(5));
    let effects = app.apply(CoreEvent::Timer(slot));
    let frames = forum_unread_frames(&effects);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].threads.len(), 40);
    // Asked already, with the same marker: not again.
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: ids[..40].to_vec(),
    }));
    assert!(forum_unread_frames(&effects).is_empty());
}

#[test]
fn forum_unreads_ignored_when_member_or_ack_changed() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    // The fixture's posts.
    let a = Snowflake(1_569_950_000_000_000_201);
    let b = Snowflake(1_569_950_000_000_000_202);
    let c = Snowflake(1_569_950_000_000_000_203);
    for id in [a, b, c] {
        Post {
            last: Some(id.0 + 500),
            ..Post::new(id.0)
        }
        .create(&mut app);
        set_read_state(&mut app, id, id.0 + 1);
    }
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: vec![a, b, c],
    }));
    assert_eq!(forum_unread_frames(&effects).len(), 1);
    let timeout = timer_of(&effects, FORUM_UNREADS_REPLY_TIMEOUT);
    assert_eq!(FORUM_UNREADS_REPLY_TIMEOUT, Duration::from_secs(15));
    // No answer within 15 s: the posts may be asked about again.
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: vec![a, b, c],
    }));
    assert!(forum_unread_frames(&effects).is_empty(), "still waiting");
    app.apply(CoreEvent::Timer(timeout));
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: vec![a, b, c],
    }));
    assert_eq!(forum_unread_frames(&effects).len(), 1);
    let timeout = timer_of(&effects, FORUM_UNREADS_REPLY_TIMEOUT);
    // `b` was read meanwhile: its count no longer applies.
    set_read_state(&mut app, b, b.0 + 3);
    let mut frame: Value = serde_json::from_str(FORUM_UNREADS).expect("forum unreads fixture");
    frame["d"]["guild_id"] = json!(GUILD.to_string());
    app.apply(gateway("FORUM_UNREADS", frame["d"].clone()));
    assert_eq!(post_card(&app, a).unread, Some(UnreadLabel::Count(3)));
    assert_eq!(post_card(&app, b).unread, None);
    assert_eq!(post_card(&app, c).unread, None, "missing");
    // Joining the post: its own read state counts, not the forum unreads.
    let mut joined = Post {
        last: Some(a.0 + 500),
        joined: true,
        ..Post::new(a.0)
    }
    .json();
    joined["newly_created"] = json!(false);
    app.apply(gateway("THREAD_UPDATE", joined));
    assert_eq!(post_card(&app, a).unread, Some(UnreadLabel::Some));
    // The reply timeout of an answered request does nothing.
    let effects = app.apply(CoreEvent::Timer(timeout));
    assert!(forum_unread_frames(&effects).is_empty());
}

// The composer ----------------------------------------------------------------------------

fn composer_error(app: &App) -> Option<String> {
    forum_view(app, app.ui.selected_channel.expect("selected"))
        .composer
        .and_then(|composer| composer.error)
}

fn type_body(app: &mut App, channel: Snowflake, text: &str) -> Vec<Effect> {
    app.apply(user(UserAction::ComposerEdited {
        channel_id: channel,
        text: text.to_owned(),
        cursor: text.len(),
    }))
}

#[test]
fn composer_validation_strings() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("  ".to_owned()),
    }));
    let composer = forum_view(&app, FORUM).composer.expect("open");
    assert_eq!(composer.placeholder, "Enter a message");
    assert!(!composer.can_submit);
    let effects = app.apply(forum(ForumAction::SubmitPost));
    assert!(api_requests(&effects).is_empty());
    assert_eq!(
        composer_error(&app).as_deref(),
        Some("Give the post a title before you send.")
    );
    // Typing clears the error; the title is cut to 100.
    app.apply(forum(ForumAction::ComposerTitle("x".repeat(150))));
    assert_eq!(composer_error(&app), None);
    assert_eq!(
        forum_view(&app, FORUM)
            .composer
            .expect("open")
            .title
            .chars()
            .count(),
        100
    );
    // Typing in the body announces no typing.
    let effects = type_body(&mut app, FORUM, "hello");
    assert!(
        !api_requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::Typing { .. }))
    );
    assert!(forum_view(&app, FORUM).composer.expect("open").can_submit);

    let texts = [
        (
            ForumComposerError::TitleRequired,
            "Give the post a title before you send.",
        ),
        (
            ForumComposerError::TagRequired,
            "Pick at least one tag for this post.",
        ),
        (
            ForumComposerError::MediaRequired,
            "Attach an image or a video to post in a media channel.",
        ),
        (
            ForumComposerError::SavedMedia,
            "Saved media cannot start a post. Upload the file instead.",
        ),
        (
            ForumComposerError::Failed("Missing permissions".to_owned()),
            "Couldn't create the post: Missing permissions",
        ),
    ];
    for (error, text) in texts {
        assert_eq!(error.text(), text);
    }
    // Saved media picked into the post.
    app.apply(user(UserAction::PickMeme {
        channel_id: FORUM,
        meme_id: Snowflake(1),
    }));
    assert_eq!(
        composer_error(&app).as_deref(),
        Some("Saved media cannot start a post. Upload the file instead.")
    );
    // Closing forgets the title, not the body draft.
    app.apply(forum(ForumAction::CloseComposer));
    assert!(forum_view(&app, FORUM).composer.is_none());
    assert_eq!(app.chat.composer.by_channel[&FORUM].text, "hello");
}

#[test]
fn require_tag_and_moderated_tags() {
    let mut app = app();
    not_owner(&mut app);
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("A title".to_owned()),
    }));
    type_body(&mut app, FORUM, "body");
    let composer = forum_view(&app, FORUM).composer.expect("open");
    assert!(composer.tag_required);
    assert_eq!(composer.tag_limit, 5);
    assert!(!composer.can_submit, "REQUIRE_TAG without a tag");
    let usable: Vec<(Snowflake, bool)> = composer
        .tags
        .iter()
        .map(|choice| (choice.tag.id, choice.usable))
        .collect();
    assert_eq!(
        usable,
        vec![(TAG_BUG, true), (TAG_FEATURE, true), (TAG_NEWS, false)]
    );
    let effects = app.apply(forum(ForumAction::SubmitPost));
    assert!(api_requests(&effects).is_empty());
    assert_eq!(
        composer_error(&app).as_deref(),
        Some("Pick at least one tag for this post.")
    );
    // A moderated tag is not taken from a non-moderator.
    app.apply(forum(ForumAction::ComposerTags(vec![TAG_NEWS, TAG_BUG])));
    assert_eq!(
        forum_view(&app, FORUM)
            .composer
            .expect("open")
            .tags
            .iter()
            .filter(|choice| choice.selected)
            .map(|choice| choice.tag.id)
            .collect::<Vec<_>>(),
        vec![TAG_BUG]
    );
    assert!(forum_view(&app, FORUM).composer.expect("open").can_submit);
    // Owners (MANAGE_THREADS) may.
    let mut app = self::app();
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer { title: None }));
    app.apply(forum(ForumAction::ComposerTags(vec![TAG_NEWS])));
    assert!(
        forum_view(&app, FORUM)
            .composer
            .expect("open")
            .tags
            .iter()
            .any(|choice| choice.tag.id == TAG_NEWS && choice.selected && choice.usable)
    );
    // More than five: the first five.
    let many: Vec<Snowflake> = (0..8).map(|n| Snowflake(1_000 + n)).collect();
    app.apply(forum(ForumAction::ComposerTags(many)));
    assert!(
        app.chat
            .forums
            .composer
            .as_ref()
            .expect("open")
            .tags
            .is_empty(),
        "unknown tags are dropped"
    );
}

#[test]
fn media_post_needs_image_or_video() {
    let mut app = app();
    select_forum(&mut app, MEDIA);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("Sunset".to_owned()),
    }));
    let composer = forum_view(&app, MEDIA).composer.expect("open");
    assert_eq!(composer.placeholder, "Add a description (optional)");
    assert!(!composer.can_submit);
    app.apply(user(UserAction::AddFiles {
        channel_id: MEDIA,
        files: vec![file(1, "notes.txt", "text/plain")],
    }));
    let effects = app.apply(forum(ForumAction::SubmitPost));
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Upload(_)))
    );
    assert_eq!(
        composer_error(&app).as_deref(),
        Some("Attach an image or a video to post in a media channel.")
    );
    app.apply(user(UserAction::AddFiles {
        channel_id: MEDIA,
        files: vec![file(2, "sunset.jpg", "image/jpeg")],
    }));
    assert!(forum_view(&app, MEDIA).composer.expect("open").can_submit);
    let effects = app.apply(forum(ForumAction::SubmitPost));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Upload(UploadCommand::StartForumPost(_))))
    );
}

#[test]
fn submit_json_without_files() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("  Drag and drop between channels ".to_owned()),
    }));
    app.apply(forum(ForumAction::ComposerTags(vec![TAG_FEATURE])));
    type_body(&mut app, FORUM, "It would be great to drag a message.");
    let effects = app.apply(forum(ForumAction::SubmitPost));
    let request = api_requests(&effects)
        .into_iter()
        .find_map(|req| match req {
            ApiRequest::CreateForumPost { forum_id, request } => Some((*forum_id, request.clone())),
            _ => None,
        })
        .expect("the post");
    assert_eq!(request.0, FORUM);
    let wire = serde_json::to_value(&*request.1).expect("json");
    assert_eq!(
        wire,
        json!({
            "name": "Drag and drop between channels",
            "applied_tags": [TAG_FEATURE.to_string()],
            "message": {"content": "It would be great to drag a message."}
        })
    );
    assert!(forum_view(&app, FORUM).composer.expect("open").submitting);
    // A second "Post" while it is on its way sends nothing.
    let effects = app.apply(forum(ForumAction::SubmitPost));
    assert!(api_requests(&effects).is_empty());

    // The media fixture carries `default_auto_archive_duration`.
    let mut app = self::app();
    select_forum(&mut app, MEDIA);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("t".to_owned()),
    }));
    app.apply(user(UserAction::AddFiles {
        channel_id: MEDIA,
        files: vec![file(2, "sunset.jpg", "image/jpeg")],
    }));
    let effects = app.apply(forum(ForumAction::SubmitPost));
    let spec = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Upload(UploadCommand::StartForumPost(spec)) => Some(spec.clone()),
            _ => None,
        })
        .expect("upload");
    assert_eq!(spec.request.auto_archive_duration, Some(10_080));
}

/// The token warning (fluxerapp/fluxer#4879); the composer's other ways out are in
/// `chat_auth_tokens.rs`.
#[test]
fn submit_with_a_token_asks_first() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("Help".to_owned()),
    }));
    let token = format!("flx_{}", "A1b2".repeat(9));
    type_body(&mut app, FORUM, &token);
    let posts = |effects: &[Effect]| {
        api_requests(effects)
            .iter()
            .filter(|req| matches!(req, ApiRequest::CreateForumPost { .. }))
            .count()
    };
    assert_eq!(posts(&app.apply(forum(ForumAction::SubmitPost))), 0);
    assert!(matches!(
        app.chat.confirm.as_ref().and_then(Confirm::held),
        Some(Held::ForumPost { .. })
    ));

    // A cancel keeps the post as it was written.
    app.apply(user(UserAction::CloseConfirm));
    assert_eq!(app.chat.confirm, None);
    let composer = forum_view(&app, FORUM).composer.expect("still open");
    assert_eq!(composer.title, "Help");
    assert!(!composer.submitting);
    assert_eq!(app.chat.composer.by_channel[&FORUM].text, token);
    assert_eq!(posts(&app.apply(user(UserAction::ConfirmAuthToken))), 0);

    // The answer about a body that changed since posts nothing, with a token or without one.
    for changed in [format!("{token} and more"), "no token any more".to_owned()] {
        type_body(&mut app, FORUM, &token);
        app.apply(forum(ForumAction::SubmitPost));
        assert!(app.chat.confirm.is_some());
        type_body(&mut app, FORUM, &changed);
        assert_eq!(posts(&app.apply(user(UserAction::ConfirmAuthToken))), 0);
        assert_eq!(app.chat.confirm, None);
        assert_eq!(app.chat.composer.by_channel[&FORUM].text, changed);
    }
    assert_eq!(posts(&app.apply(forum(ForumAction::SubmitPost))), 1);

    // The title is sent too.
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some(token.clone()),
    }));
    type_body(&mut app, FORUM, "what is this?");
    assert_eq!(posts(&app.apply(forum(ForumAction::SubmitPost))), 0);
    app.apply(forum(ForumAction::ComposerTitle(format!("{token} help"))));
    assert_eq!(posts(&app.apply(user(UserAction::ConfirmAuthToken))), 0);
    assert_eq!(app.chat.confirm, None);
    assert_eq!(posts(&app.apply(forum(ForumAction::SubmitPost))), 0);
    assert_eq!(posts(&app.apply(user(UserAction::ConfirmAuthToken))), 1);
    assert_eq!(app.chat.confirm, None);
}

#[test]
fn submit_with_files_emits_forum_post_upload() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("Screenshots".to_owned()),
    }));
    app.apply(user(UserAction::AddFiles {
        channel_id: FORUM,
        files: vec![
            file(1, "SPOILER_a.png", "image/png"),
            file(2, "b.txt", "text/plain"),
        ],
    }));
    type_body(&mut app, FORUM, "see these");
    let effects = app.apply(forum(ForumAction::SubmitPost));
    assert!(
        api_requests(&effects)
            .iter()
            .all(|req| !matches!(req, ApiRequest::CreateForumPost { .. }))
    );
    let spec = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Upload(UploadCommand::StartForumPost(spec)) => Some(spec.clone()),
            _ => None,
        })
        .expect("a forum post upload");
    assert_eq!(spec.forum_id, FORUM);
    assert_eq!(spec.mode, UploadPath::Multipart);
    assert_eq!(spec.files.len(), 2);
    assert_eq!(spec.request.name, "Screenshots");
    assert_eq!(spec.request.message.content, "see these");
    let attachments = serde_json::to_value(&spec.request.message.attachments).expect("json");
    // The multipart form's `files[n]` index, as the message send writes it.
    assert_eq!(attachments[0]["id"], json!("0"));
    assert_eq!(attachments[0]["filename"], json!("SPOILER_a.png"));
    assert_eq!(attachments[1]["id"], json!("1"));
    assert_eq!(attachments[1]["filename"], json!("b.txt"));
    // The files left the composer with the job; progress is the job's.
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&FORUM)
            .is_none_or(|draft| draft.attachments.is_empty())
    );
    let job = app.chat.uploads.forum_posts.get(&spec.nonce).expect("job");
    assert_eq!(job.forum_id, FORUM);
    app.apply(CoreEvent::Upload(UploadEvent::Progress {
        nonce: spec.nonce.clone(),
        sent: 512,
        total: 2048,
    }));
    assert_eq!(app.chat.uploads.forum_posts[&spec.nonce].sent, 512);

    // A failure puts the files and the text back and says why.
    app.apply(CoreEvent::Upload(UploadEvent::Failed {
        nonce: spec.nonce.clone(),
        error: CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: "Invalid form body".to_owned(),
        },
    }));
    assert!(app.chat.uploads.forum_posts.is_empty());
    let draft = &app.chat.composer.by_channel[&FORUM];
    assert_eq!(draft.attachments.len(), 2);
    assert_eq!(draft.text, "see these");
    assert_eq!(
        app.chat.forums.toast.as_deref(),
        Some("Couldn't create the post: Invalid form body")
    );
    assert!(forum_view(&app, FORUM).composer.expect("still open").title == "Screenshots");
    assert!(!forum_view(&app, FORUM).composer.expect("open").submitting);
}

#[test]
fn cancelled_forum_post_upload_reopens_composer() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("Screenshots".to_owned()),
    }));
    app.apply(user(UserAction::AddFiles {
        channel_id: FORUM,
        files: vec![file(1, "a.png", "image/png")],
    }));
    type_body(&mut app, FORUM, "see this");
    let effects = app.apply(forum(ForumAction::SubmitPost));
    let nonce = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Upload(UploadCommand::StartForumPost(spec)) => Some(spec.nonce.clone()),
            _ => None,
        })
        .expect("a forum post upload");
    assert!(forum_view(&app, FORUM).composer.expect("open").submitting);

    // The runtime reports nothing after a cancel: the composer is free again at once.
    let effects = app.apply(user(UserAction::CancelUpload {
        nonce: nonce.clone(),
    }));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Upload(UploadCommand::Cancel { .. })))
    );
    assert!(app.chat.uploads.forum_posts.is_empty());
    let draft = &app.chat.composer.by_channel[&FORUM];
    assert_eq!(draft.text, "see this");
    assert_eq!(draft.attachments.len(), 1);
    let composer = forum_view(&app, FORUM).composer.expect("still open");
    assert!(!composer.submitting);
    assert_eq!(composer.title, "Screenshots");
    app.apply(forum(ForumAction::CloseComposer));
    assert!(forum_view(&app, FORUM).composer.is_none());
}

#[test]
fn post_created_opens_post() {
    let mut app = plain_app();
    let mut channel = app.channels.by_id[&FORUM].clone();
    channel.rate_limit_per_user = Some(30);
    app.channels.by_id.insert(FORUM, channel);
    not_owner(&mut app);
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("Drag and drop".to_owned()),
    }));
    type_body(&mut app, FORUM, "body text");
    let effects = app.apply(forum(ForumAction::SubmitPost));
    assert!(
        api_requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::CreateForumPost { .. }))
    );
    let mut value: Value = serde_json::from_str(FORUM_POST_CREATED).expect("created fixture");
    value["guild_id"] = json!(GUILD.to_string());
    value["parent_id"] = json!(FORUM.to_string());
    let created: ForumPostCreated = serde_json::from_value(value).expect("created");
    let effects = app.apply(CoreEvent::Api(ApiResult::ForumPostCreated(Box::new(
        created,
    ))));
    // The post opens in the side panel, without a fetch.
    assert_eq!(app.chat.threads.open_panel, Some(CREATED_POST));
    assert!(
        api_requests(&effects)
            .iter()
            .all(|req| !matches!(req, ApiRequest::FetchChannel { .. }))
    );
    // The composer closed; the body draft is gone.
    assert!(forum_view(&app, FORUM).composer.is_none());
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&FORUM)
            .is_none_or(|draft| draft.text.is_empty())
    );
    // The starter came with it.
    assert!(matches!(
        post_card(&app, CREATED_POST).preview,
        PostPreview::Text(_)
    ));
    // The forum's slowmode: no new post for 30 s.
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("Another".to_owned()),
    }));
    type_body(&mut app, FORUM, "more");
    let composer = forum_view(&app, FORUM).composer.expect("open");
    assert_eq!(composer.cooldown, 30);
    assert!(!composer.can_submit);
    let effects = app.apply(forum(ForumAction::SubmitPost));
    assert!(api_requests(&effects).is_empty());
    assert_eq!(
        composer_error(&app).as_deref(),
        Some("You can start another thread in 30 seconds.")
    );

    // A failed post keeps the draft and says why.
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    app.apply(forum(ForumAction::OpenComposer {
        title: Some("Nope".to_owned()),
    }));
    type_body(&mut app, FORUM, "kept");
    let effects = app.apply(forum(ForumAction::SubmitPost));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::CreateForumPost { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the post");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 403,
            code: Some("MISSING_PERMISSIONS".to_owned()),
            message: "Missing Permissions".to_owned(),
        },
    });
    assert_eq!(app.chat.composer.by_channel[&FORUM].text, "kept");
    assert_eq!(
        app.chat.forums.toast.as_deref(),
        Some("Couldn't create the post: Missing Permissions")
    );
    let composer = forum_view(&app, FORUM).composer.expect("still open");
    assert_eq!(composer.title, "Nope");
    assert!(!composer.submitting);
}

#[test]
fn thread_create_newly_created_then_starter_message() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let mut frame: Value = serde_json::from_str(THREAD_CREATE_POST).expect("thread create fixture");
    frame["d"]["guild_id"] = json!(GUILD.to_string());
    frame["d"]["parent_id"] = json!(FORUM.to_string());
    app.apply(gateway("THREAD_CREATE", frame["d"].clone()));
    assert_eq!(section_posts(&app, FORUM), vec![(None, vec![CREATED_POST])]);
    assert_eq!(post_card(&app, CREATED_POST).preview, PostPreview::Loading);
    let mut starter = message(CREATED_POST, CREATED_POST, ME, json!({}));
    starter["content"] = json!("Starter");
    app.apply(gateway("MESSAGE_CREATE", starter));
    let card = post_card(&app, CREATED_POST);
    assert_eq!(card.preview, PostPreview::Text("Starter".to_owned()));
    // No post data is needed for it.
    let effects = app.apply(forum(ForumAction::Visible {
        forum_id: FORUM,
        post_ids: vec![CREATED_POST],
    }));
    assert!(post_data_requests(&effects).is_empty());
    // The starter's failure: the server deletes the post.
    app.apply(gateway(
        "THREAD_DELETE",
        json!({"id": CREATED_POST.to_string(), "guild_id": GUILD.to_string(),
               "parent_id": FORUM.to_string(), "type": 11}),
    ));
    assert!(section_posts(&app, FORUM).is_empty());
}

// Post actions ----------------------------------------------------------------------------

fn reaction_requests(effects: &[Effect]) -> Vec<(bool, Snowflake, Snowflake, ReactionEmoji)> {
    api_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::AddReaction {
                channel_id,
                message_id,
                emoji,
            } => Some((true, *channel_id, *message_id, emoji.clone())),
            ApiRequest::RemoveOwnReaction {
                channel_id,
                message_id,
                emoji,
            } => Some((false, *channel_id, *message_id, emoji.clone())),
            _ => None,
        })
        .collect()
}

fn thumbs_up() -> ReactionEmoji {
    ReactionEmoji {
        id: None,
        name: "👍".to_owned(),
        animated: false,
    }
}

#[test]
fn default_reaction_toggles_on_starter_disabled_when_locked() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let post = Post::new(CREATED_POST.0).create(&mut app);
    // No card reaction until the starter is known.
    assert!(post_card(&app, post).reaction.is_none());
    app.apply(CoreEvent::Api(ApiResult::PostData {
        forum_id: FORUM,
        data: post_data_with(vec![(
            post,
            Some(starter(
                post,
                json!({"reactions": [{"emoji": {"id": null, "name": "👍"}, "count": 2}]}),
            )),
        )]),
    }));
    let reaction = post_card(&app, post).reaction.expect("default reaction");
    assert_eq!(reaction.emoji, thumbs_up());
    assert_eq!(
        (reaction.count, reaction.me, reaction.enabled),
        (2, false, true)
    );

    let effects = app.apply(forum(ForumAction::ToggleDefaultReaction(post)));
    // On the starter: the message id is the post id.
    assert_eq!(
        reaction_requests(&effects),
        vec![(true, post, post, thumbs_up())]
    );
    let reaction = post_card(&app, post).reaction.expect("default reaction");
    assert_eq!((reaction.count, reaction.me), (3, true));
    // The server's echo does not count twice.
    app.apply(gateway(
        "MESSAGE_REACTION_ADD",
        json!({"channel_id": post.to_string(), "message_id": post.to_string(),
               "guild_id": GUILD.to_string(), "user_id": ME.to_string(),
               "emoji": {"id": null, "name": "👍"}}),
    ));
    assert_eq!(post_card(&app, post).reaction.expect("r").count, 3);
    // Someone else reacts.
    app.apply(gateway(
        "MESSAGE_REACTION_ADD",
        json!({"channel_id": post.to_string(), "message_id": post.to_string(),
               "guild_id": GUILD.to_string(), "user_id": ADA.to_string(),
               "emoji": {"id": null, "name": "👍"}}),
    ));
    assert_eq!(post_card(&app, post).reaction.expect("r").count, 4);
    // Toggle off; it fails: back to on.
    let effects = app.apply(forum(ForumAction::ToggleDefaultReaction(post)));
    assert_eq!(
        reaction_requests(&effects),
        vec![(false, post, post, thumbs_up())]
    );
    assert_eq!(post_card(&app, post).reaction.expect("r").count, 3);
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the request");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    let reaction = post_card(&app, post).reaction.expect("r");
    assert_eq!((reaction.count, reaction.me), (4, true));

    // Locked or archived posts: disabled, nothing sent.
    for (locked, archived) in [(true, false), (false, true)] {
        let mut json = Post {
            locked,
            archived,
            ..Post::new(post.0)
        }
        .json();
        json["newly_created"] = json!(false);
        app.apply(gateway("THREAD_UPDATE", json));
        assert!(!post_card(&app, post).reaction.expect("r").enabled);
        let effects = app.apply(forum(ForumAction::ToggleDefaultReaction(post)));
        assert!(reaction_requests(&effects).is_empty());
    }
}

#[test]
fn follow_joins_and_leaves() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let post = Post::new(CREATED_POST.0).create(&mut app);
    let effects = app.apply(forum(ForumAction::FollowPost(post, true)));
    assert!(
        api_requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::JoinThread { thread_id } if *thread_id == post))
    );
    // Following already: nothing.
    let joined = Post {
        joined: true,
        ..Post::new(post.0)
    };
    app.apply(gateway("THREAD_UPDATE", joined.json()));
    let effects = app.apply(forum(ForumAction::FollowPost(post, true)));
    assert!(api_requests(&effects).is_empty());
    let effects = app.apply(forum(ForumAction::FollowPost(post, false)));
    assert!(
        api_requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::LeaveThread { thread_id } if *thread_id == post))
    );
    // An archived post cannot be joined.
    let archived = Post {
        archived: true,
        ..Post::new(post.0 + 1)
    }
    .create(&mut app);
    let effects = app.apply(forum(ForumAction::FollowPost(archived, true)));
    assert!(api_requests(&effects).is_empty());
}

fn edits(effects: &[Effect]) -> Vec<(Snowflake, fluxer_proto::models::EditThreadRequest)> {
    api_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::EditThread { thread_id, request } => Some((*thread_id, request.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn pin_post_one_per_forum() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let a = Post {
        flags: 1 << 8,
        ..Post::new(100)
    }
    .create(&mut app);
    let b = Post::new(200).create(&mut app);
    let effects = app.apply(forum(ForumAction::PinPost(a, true)));
    let edit = edits(&effects);
    assert_eq!(edit.len(), 1);
    assert_eq!(edit[0].0, a);
    // The other flags are kept.
    assert_eq!(edit[0].1.flags, Some(2 | (1 << 8)));
    assert_eq!(edit[0].1.applied_tags, None);
    // The server says it is pinned.
    let mut pinned = Post {
        flags: 2 | (1 << 8),
        ..Post::new(100)
    }
    .json();
    pinned["newly_created"] = json!(false);
    app.apply(gateway("THREAD_UPDATE", pinned));
    // One pinned post per forum: pinning another is refused here.
    let effects = app.apply(forum(ForumAction::PinPost(b, true)));
    assert!(edits(&effects).is_empty());
    // Unpin.
    let effects = app.apply(forum(ForumAction::PinPost(a, false)));
    assert_eq!(edits(&effects)[0].1.flags, Some(1 << 8));
    // Only moderators.
    not_owner(&mut app);
    let effects = app.apply(forum(ForumAction::PinPost(a, false)));
    assert!(edits(&effects).is_empty());
}

#[test]
fn edit_tags_limit_5() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let post = Post {
        owner: ME,
        ..Post::new(100)
    }
    .create(&mut app);
    let effects = app.apply(forum(ForumAction::EditPostTags {
        post_id: post,
        tags: vec![TAG_BUG, TAG_FEATURE],
    }));
    let edit = edits(&effects);
    assert_eq!(edit.len(), 1);
    assert_eq!(edit[0].1.applied_tags, Some(vec![TAG_BUG, TAG_FEATURE]));
    assert_eq!(edit[0].1.flags, None);
    // More than five tags: refused.
    let six: Vec<Snowflake> = vec![TAG_BUG; 6];
    let effects = app.apply(forum(ForumAction::EditPostTags {
        post_id: post,
        tags: six,
    }));
    assert!(edits(&effects).is_empty());
    // The post's owner who is not a moderator: not the moderated tag.
    not_owner(&mut app);
    let effects = app.apply(forum(ForumAction::EditPostTags {
        post_id: post,
        tags: vec![TAG_NEWS],
    }));
    assert!(edits(&effects).is_empty());
    let effects = app.apply(forum(ForumAction::EditPostTags {
        post_id: post,
        tags: vec![TAG_BUG],
    }));
    assert_eq!(edits(&effects).len(), 1);
    // Someone else's post: not at all.
    let theirs = Post::new(300).create(&mut app);
    let effects = app.apply(forum(ForumAction::EditPostTags {
        post_id: theirs,
        tags: vec![TAG_BUG],
    }));
    assert!(edits(&effects).is_empty());
}

#[test]
fn copy_post_link() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let post = Post::new(CREATED_POST.0).create(&mut app);
    let effects = app.apply(forum(ForumAction::CopyPostLink(post)));
    let copied: Vec<String> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Clipboard(flaxative_core::chat::ClipboardWrite::Text(text)) => {
                Some(text.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(copied.len(), 1);
    assert!(
        copied[0].ends_with(&format!("/channels/{GUILD}/{post}")),
        "{copied:?}"
    );
    assert_eq!(app.chat.forums.toast.as_deref(), Some("Post link copied"));
}

#[test]
fn empty_and_error_states() {
    let mut app = plain_app();
    let effects = select_all(&mut app, FORUM);
    let (id, query) = searches(&effects).pop().expect("archived page");
    assert_eq!(forum_view(&app, FORUM).state, ListState::Loading);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(forum_view(&app, FORUM).state, ListState::Failed);
    let effects = app.apply(forum(ForumAction::Retry));
    let (_, again) = searches(&effects).pop().expect("again");
    assert_eq!(again, query);
    answer_search(&mut app, again, page(&[], false, true));
    let view = forum_view(&app, FORUM);
    assert_eq!(view.state, ListState::Empty);
    assert!(view.sections.is_empty());
    assert!(!view.can_load_older);

    // Without SEND_MESSAGES: no "New post", and the search placeholder changes in the UI.
    not_owner(&mut app);
    let mut channel = app.channels.by_id[&FORUM].clone();
    channel
        .permission_overwrites
        .push(fluxer_proto::PermissionOverwrite {
            id: GUILD,
            kind: 0,
            allow: fluxer_proto::Permissions::empty(),
            deny: fluxer_proto::Permissions::SEND_MESSAGES,
        });
    app.channels.by_id.insert(FORUM, channel);
    let view = forum_view(&app, FORUM);
    assert!(!view.can_post);
    let effects = app.apply(forum(ForumAction::OpenComposer { title: None }));
    assert!(effects.is_empty() || forum_view(&app, FORUM).composer.is_none());
    assert!(forum_view(&app, FORUM).composer.is_none());

    // An unknown forum is an empty model, never a panic.
    let view = forum_view(&app, Snowflake(42));
    assert!(view.sections.is_empty());
    let card = post_card(&app, Snowflake(43));
    assert_eq!(card.preview, PostPreview::Loading);
    // Starting a post in an unknown forum does nothing.
    let _ = StartForumPost {
        name: String::new(),
        auto_archive_duration: None,
        rate_limit_per_user: None,
        applied_tags: Vec::new(),
        message: fluxer_proto::models::ForumPostMessage::default(),
    };
}

// Card reactions (#620) ---------------------------------------------------------------------

fn emoji_json(name: &str) -> Value {
    json!({"id": null, "name": name})
}

fn custom_party() -> ReactionEmoji {
    ReactionEmoji {
        id: Some(Snowflake(1_569_950_000_000_000_777)),
        name: "party".to_owned(),
        animated: true,
    }
}

/// The card's reaction pills as `(emoji, count, me)`.
fn card_pills(app: &App, post: Snowflake) -> Vec<(ReactionEmoji, u32, bool)> {
    post_card(app, post)
        .reactions
        .into_iter()
        .map(|pill| (pill.emoji.reaction_emoji(), pill.count, pill.me))
        .collect()
}

fn unicode(name: &str) -> ReactionEmoji {
    ReactionEmoji {
        id: None,
        name: name.to_owned(),
        animated: false,
    }
}

fn reaction_event(
    t: &str,
    post: Snowflake,
    message: Snowflake,
    who: Snowflake,
    emoji: Value,
) -> CoreEvent {
    gateway(
        t,
        json!({"channel_id": post.to_string(), "message_id": message.to_string(),
               "guild_id": GUILD.to_string(), "user_id": who.to_string(), "emoji": emoji}),
    )
}

#[test]
fn card_shows_starter_reactions_from_post_data_and_search() {
    let mut app = plain_app();
    let effects = select_all(&mut app, FORUM);
    // An active post: its starter comes with the post data the cards ask for.
    let active = Post::new(1_569_950_000_000_000_301).create(&mut app);
    assert!(post_card(&app, active).reactions.is_empty());
    app.apply(CoreEvent::Api(ApiResult::PostData {
        forum_id: FORUM,
        data: post_data_with(vec![(
            active,
            Some(starter(
                active,
                json!({"reactions": [
                    {"emoji": {"id": null, "name": "🎉"}, "count": 3},
                    {"emoji": {"id": null, "name": "👍"}, "count": 2, "me": true},
                    {"emoji": {"id": custom_party().id.expect("id").to_string(),
                               "name": "party", "animated": true}, "count": 1, "me": true},
                ]}),
            )),
        )]),
    }));
    // Every reaction but the forum's default one (👍, which the footer button shows), in the
    // server's order, with the user's own marked.
    assert_eq!(
        card_pills(&app, active),
        vec![(unicode("🎉"), 3, false), (custom_party(), 1, true)]
    );
    let card = post_card(&app, active);
    assert!(card.reactions_enabled);
    let default = card.reaction.expect("the default reaction");
    assert_eq!((default.count, default.me), (2, true));

    // An archived post: its starter comes with the search page, no request per post.
    let (_, query) = searches(&effects)
        .into_iter()
        .next()
        .expect("the archived list's search");
    let archived = Snowflake(1_569_950_000_000_000_302);
    let mut response: Value = serde_json::to_value(page(&[archived.0], false, true)).expect("page");
    response["first_messages"] = json!([message(
        archived,
        archived,
        ADA,
        json!({"reactions": [{"emoji": {"id": null, "name": "🚀"}, "count": 4}]}),
    )]);
    answer_search(
        &mut app,
        query,
        serde_json::from_value(response).expect("search response"),
    );
    assert_eq!(card_pills(&app, archived), vec![(unicode("🚀"), 4, false)]);
    // Archived: shown, but a click does nothing.
    assert!(!post_card(&app, archived).reactions_enabled);
    let effects = app.apply(forum(ForumAction::ToggleReaction {
        post: archived,
        emoji: unicode("🚀"),
    }));
    assert!(reaction_requests(&effects).is_empty());
    assert_eq!(card_pills(&app, archived), vec![(unicode("🚀"), 4, false)]);
}

#[test]
fn card_reactions_without_default_reaction_show_every_reaction() {
    let mut channel = in_guild(CHANNEL_FORUM);
    channel.default_reaction_emoji = None;
    channel.flags = 0;
    let mut app = app_with(channel);
    select_forum(&mut app, FORUM);
    let post = Post::new(CREATED_POST.0).create(&mut app);
    app.apply(CoreEvent::Api(ApiResult::PostData {
        forum_id: FORUM,
        data: post_data_with(vec![(
            post,
            Some(starter(
                post,
                json!({"reactions": [
                    {"emoji": {"id": null, "name": "👍"}, "count": 2},
                    {"emoji": {"id": null, "name": "❤️"}, "count": 1},
                ]}),
            )),
        )]),
    }));
    let card = post_card(&app, post);
    assert!(card.reaction.is_none());
    assert_eq!(
        card_pills(&app, post),
        vec![(unicode("👍"), 2, false), (unicode("❤️"), 1, false)]
    );
}

#[test]
fn card_reactions_follow_reaction_events_on_the_starter() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let post = Post::new(CREATED_POST.0).create(&mut app);
    app.apply(CoreEvent::Api(ApiResult::PostData {
        forum_id: FORUM,
        data: post_data_with(vec![(post, Some(starter(post, json!({}))))]),
    }));
    assert!(card_pills(&app, post).is_empty());

    // Someone reacts with a new emoji, then another with the same one.
    app.apply(reaction_event(
        "MESSAGE_REACTION_ADD",
        post,
        post,
        ADA,
        emoji_json("🎉"),
    ));
    assert_eq!(card_pills(&app, post), vec![(unicode("🎉"), 1, false)]);
    app.apply(gateway(
        "MESSAGE_REACTION_ADD_MANY",
        json!({"channel_id": post.to_string(), "message_id": post.to_string(),
        "guild_id": GUILD.to_string(),
        "reactions": [
            {"user_id": ME.to_string(), "emoji": emoji_json("🎉")},
            {"user_id": ADA.to_string(), "emoji": emoji_json("🚀")},
        ]}),
    ));
    assert_eq!(
        card_pills(&app, post),
        vec![(unicode("🎉"), 2, true), (unicode("🚀"), 1, false)]
    );
    // A reaction on a reply in the post is not the starter's.
    let reply = Snowflake(post.0 + 50);
    app.apply(reaction_event(
        "MESSAGE_REACTION_ADD",
        post,
        reply,
        ADA,
        emoji_json("🔥"),
    ));
    assert_eq!(card_pills(&app, post).len(), 2);
    // The default reaction stays in the footer button, not among the pills.
    app.apply(reaction_event(
        "MESSAGE_REACTION_ADD",
        post,
        post,
        ADA,
        emoji_json("👍"),
    ));
    assert_eq!(card_pills(&app, post).len(), 2);
    assert_eq!(post_card(&app, post).reaction.expect("default").count, 1);

    // Removals: one user's, then every 🚀, then everything.
    app.apply(reaction_event(
        "MESSAGE_REACTION_REMOVE",
        post,
        post,
        ME,
        emoji_json("🎉"),
    ));
    assert_eq!(
        card_pills(&app, post),
        vec![(unicode("🎉"), 1, false), (unicode("🚀"), 1, false)]
    );
    app.apply(gateway(
        "MESSAGE_REACTION_REMOVE_EMOJI",
        json!({"channel_id": post.to_string(), "message_id": post.to_string(),
               "guild_id": GUILD.to_string(), "emoji": emoji_json("🚀")}),
    ));
    assert_eq!(card_pills(&app, post), vec![(unicode("🎉"), 1, false)]);
    app.apply(gateway(
        "MESSAGE_REACTION_REMOVE_ALL",
        json!({"channel_id": post.to_string(), "message_id": post.to_string(),
               "guild_id": GUILD.to_string()}),
    ));
    assert!(card_pills(&app, post).is_empty());
    assert_eq!(post_card(&app, post).reaction.expect("default").count, 0);
}

#[test]
fn card_reaction_pill_toggles_the_users_reaction_on_the_starter() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let post = Post::new(CREATED_POST.0).create(&mut app);
    app.apply(CoreEvent::Api(ApiResult::PostData {
        forum_id: FORUM,
        data: post_data_with(vec![(
            post,
            Some(starter(
                post,
                json!({"reactions": [{"emoji": {"id": null, "name": "🎉"}, "count": 2}]}),
            )),
        )]),
    }));
    let party = unicode("🎉");
    let toggle = || {
        forum(ForumAction::ToggleReaction {
            post,
            emoji: unicode("🎉"),
        })
    };

    // Add: on the starter (its id is the post's), shown at once.
    let effects = app.apply(toggle());
    assert_eq!(
        reaction_requests(&effects),
        vec![(true, post, post, party.clone())]
    );
    assert_eq!(card_pills(&app, post), vec![(party.clone(), 3, true)]);
    // The echo does not count twice.
    app.apply(reaction_event(
        "MESSAGE_REACTION_ADD",
        post,
        post,
        ME,
        emoji_json("🎉"),
    ));
    assert_eq!(card_pills(&app, post), vec![(party.clone(), 3, true)]);

    // Take it back; the request fails: back on.
    let effects = app.apply(toggle());
    assert_eq!(
        reaction_requests(&effects),
        vec![(false, post, post, party.clone())]
    );
    assert_eq!(card_pills(&app, post), vec![(party.clone(), 2, false)]);
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the request");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(card_pills(&app, post), vec![(party.clone(), 3, true)]);

    // A locked post: shown, not clickable, nothing sent.
    let mut json = Post {
        locked: true,
        ..Post::new(post.0)
    }
    .json();
    json["newly_created"] = json!(false);
    app.apply(gateway("THREAD_UPDATE", json));
    assert!(!post_card(&app, post).reactions_enabled);
    let effects = app.apply(toggle());
    assert!(reaction_requests(&effects).is_empty());
    assert_eq!(card_pills(&app, post), vec![(party, 3, true)]);
}

// The archived-post filter (#780) ------------------------------------------------------------

/// The pinned post, two active posts and two archived ones in the store.
fn filter_forum(app: &mut App) -> (Snowflake, Vec<Snowflake>, Vec<Snowflake>) {
    let pinned = Post {
        flags: 2,
        ..Post::new(100)
    }
    .create(app);
    let active = vec![Post::new(600).create(app), Post::new(500).create(app)];
    let archived = vec![
        Post {
            archived: true,
            ..Post::new(900)
        }
        .create(app),
        Post {
            archived: true,
            ..Post::new(800)
        }
        .create(app),
    ];
    (pinned, active, archived)
}

fn set_filter(app: &mut App, filter: ArchivedFilter) -> Vec<Effect> {
    app.apply(forum(ForumAction::SetArchivedFilter(filter)))
}

#[test]
fn archived_filter_lists_each_value() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let (pinned, active, archived) = filter_forum(&mut app);
    let current = [vec![pinned], active.clone()].concat();

    // "Active", the default: the pinned and active posts, no "Older posts", and the quiet
    // "Show archived posts" at the end.
    let view = forum_view(&app, FORUM);
    assert_eq!(view.archived_filter, ArchivedFilter::Active);
    assert_eq!(section_posts(&app, FORUM), vec![(None, current.clone())]);
    assert!(view.show_archived);
    assert!(!view.can_load_older);
    assert_eq!(view.state, ListState::Ready);

    // "Archived": only the archived posts, in one untitled run.
    set_filter(&mut app, ArchivedFilter::Archived);
    let view = forum_view(&app, FORUM);
    assert_eq!(view.archived_filter, ArchivedFilter::Archived);
    assert!(!view.show_archived);
    assert_eq!(section_posts(&app, FORUM), vec![(None, archived.clone())]);

    // "All": the original's list.
    set_filter(&mut app, ArchivedFilter::All);
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, current), (Some("Older posts".to_owned()), archived)]
    );
    assert!(!forum_view(&app, FORUM).show_archived);

    // The tag filter and the sort keep applying under every filter.
    let mut tagged = Post {
        archived: true,
        tags: vec![TAG_BUG],
        ..Post::new(700)
    };
    tagged.last = Some(950);
    let tagged = tagged.create(&mut app);
    set_filter(&mut app, ArchivedFilter::Archived);
    app.apply(forum(ForumAction::ToggleTag(TAG_BUG)));
    assert_eq!(section_posts(&app, FORUM), vec![(None, vec![tagged])]);
    app.apply(forum(ForumAction::ClearTags));
    app.apply(forum(ForumAction::SetSort(ForumSortOrder::CreationTime)));
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, vec![Snowflake(900), Snowflake(800), tagged])]
    );
    // Archived cards say so; active ones do not.
    assert!(post_card(&app, tagged).archived);
    assert!(!post_card(&app, pinned).archived);
    assert!(!post_card(&app, active[0]).archived);
}

#[test]
fn active_filter_loads_no_archived_posts_until_all_is_chosen() {
    let mut app = plain_app();
    // Fewer than 25 active posts: the original (and "All") would load the first archived
    // page by itself; "Active" does not.
    let effects = select_forum(&mut app, FORUM);
    assert!(searches(&effects).is_empty(), "{effects:#?}");
    let active = Post::new(500).create(&mut app);
    let effects = app.apply(forum(ForumAction::SetLayout(ForumLayout::Grid)));
    assert!(searches(&effects).is_empty());
    let effects = app.apply(forum(ForumAction::LoadOlder));
    assert!(
        searches(&effects).is_empty(),
        "nothing older to load in Active"
    );
    assert_eq!(section_posts(&app, FORUM), vec![(None, vec![active])]);

    // No active post: its own empty state, not the skeletons of a list being loaded.
    let mut empty = plain_app();
    select_forum(&mut empty, FORUM);
    let view = forum_view(&empty, FORUM);
    assert_eq!(view.state, ListState::EmptyActive);
    assert!(view.show_archived);

    // "Show archived posts" chooses "All": the first archived page is asked for.
    let effects = set_filter(&mut app, ArchivedFilter::All);
    let (_, query) = searches(&effects).pop().expect("the first archived page");
    assert_eq!(query.archived, Some(true));
    assert_eq!(query.offset, 0);
    assert_eq!(forum_view(&app, FORUM).state, ListState::Loading);
    answer_search(&mut app, query, page(&[1_000, 1_001], false, true));
    assert_eq!(
        section_posts(&app, FORUM),
        vec![
            (None, vec![active]),
            (
                Some("Older posts".to_owned()),
                vec![Snowflake(1_001), Snowflake(1_000)]
            )
        ]
    );
    // Back to "Active": the loaded page stays in memory but is not shown, and nothing is
    // asked again; "Archived" shows it without asking again either.
    let effects = set_filter(&mut app, ArchivedFilter::Active);
    assert!(searches(&effects).is_empty());
    assert_eq!(section_posts(&app, FORUM), vec![(None, vec![active])]);
    let effects = set_filter(&mut app, ArchivedFilter::Archived);
    assert!(searches(&effects).is_empty());
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, vec![Snowflake(1_001), Snowflake(1_000)])]
    );
}

#[test]
fn archived_filter_loads_pages_and_load_older() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    // 25 active posts: "All" would wait for "Load older posts"; "Archived" loads at once.
    for id in 2_000..2_025 {
        Post::new(id).create(&mut app);
    }
    let effects = set_filter(&mut app, ArchivedFilter::All);
    assert!(searches(&effects).is_empty());
    assert!(forum_view(&app, FORUM).can_load_older);
    let effects = set_filter(&mut app, ArchivedFilter::Archived);
    let (_, first) = searches(&effects).pop().expect("the first archived page");
    let view = forum_view(&app, FORUM);
    assert_eq!(view.state, ListState::Loading);
    assert!(view.sections.is_empty(), "no active post under Archived");
    let ids: Vec<u64> = (1_000..1_025).collect();
    answer_search(&mut app, first, page(&ids, true, true));
    let view = forum_view(&app, FORUM);
    assert_eq!(view.state, ListState::Ready);
    assert!(view.can_load_older);
    assert_eq!(view.sections.len(), 1);
    assert_eq!(view.sections[0].title, None);
    assert_eq!(view.sections[0].posts.len(), 25);
    let effects = app.apply(forum(ForumAction::LoadOlder));
    let (_, second) = searches(&effects).pop().expect("the next page");
    assert_eq!(second.offset, 25);
    answer_search(&mut app, second, page(&[], false, true));
    assert!(!forum_view(&app, FORUM).can_load_older);

    // A forum without archived posts.
    let mut empty = plain_app();
    select_forum(&mut empty, FORUM);
    let effects = set_filter(&mut empty, ArchivedFilter::Archived);
    let (_, query) = searches(&effects).pop().expect("the first archived page");
    answer_search(&mut empty, query, page(&[], false, true));
    assert_eq!(forum_view(&empty, FORUM).state, ListState::EmptyArchived);
}

#[test]
fn search_ignores_the_archived_filter() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    filter_forum(&mut app);
    for filter in [ArchivedFilter::Active, ArchivedFilter::Archived] {
        set_filter(&mut app, filter);
        let effects = app.apply(forum(ForumAction::Search("post".to_owned())));
        let effects = app.apply(CoreEvent::Timer(timer_of(&effects, SEARCH_DEBOUNCE)));
        let (_, query) = searches(&effects).pop().expect("the search");
        // Active and archived posts alike, as the original's search.
        assert_eq!(query.archived, None);
        let mut results = page(&[3_000], false, false);
        if let ThreadSearchResponse::Results(results) = &mut results {
            let mut old = Post::new(3_001);
            old.archived = true;
            results
                .threads
                .push(serde_json::from_value(old.json()).expect("a post"));
            results.total_results = 2;
        }
        answer_search(&mut app, query, results);
        let view = forum_view(&app, FORUM);
        // One list of results, no "Older posts", no "Show archived posts".
        assert_eq!(
            section_posts(&app, FORUM),
            vec![(None, vec![Snowflake(3_000), Snowflake(3_001)])],
            "{filter:?}"
        );
        assert!(!view.show_archived);
        assert_eq!(view.state, ListState::Ready);
        assert!(post_card(&app, Snowflake(3_001)).archived);
        app.apply(forum(ForumAction::ClearSearch));
    }
}

#[test]
fn thread_update_archiving_a_post_moves_it_out_of_active() {
    let mut app = plain_app();
    select_forum(&mut app, FORUM);
    let (pinned, active, _) = filter_forum(&mut app);
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, vec![pinned, active[0], active[1]])]
    );
    let mut closed = Post::new(600);
    closed.archived = true;
    app.apply(gateway("THREAD_UPDATE", closed.json()));
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, vec![pinned, active[1]])]
    );
    assert!(post_card(&app, active[0]).archived);
    set_filter(&mut app, ArchivedFilter::Archived);
    assert!(section_posts(&app, FORUM)[0].1.contains(&active[0]));
    // Reopened: back in "Active".
    set_filter(&mut app, ArchivedFilter::Active);
    app.apply(gateway("THREAD_UPDATE", Post::new(600).json()));
    assert_eq!(
        section_posts(&app, FORUM),
        vec![(None, vec![pinned, active[0], active[1]])]
    );
}

fn saved(effects: &[Effect]) -> Vec<AccountLocal> {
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

#[test]
fn archived_filter_remembered_per_forum_in_local_settings() {
    let settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    let mut app = loaded_app(settings.clone());
    select_forum(&mut app, FORUM);
    let effects = set_filter(&mut app, ArchivedFilter::Archived);
    let written = saved(&effects).pop().expect("the settings are saved");
    assert_eq!(
        written.forum_filters.entries(),
        [(FORUM, ArchivedFilter::Archived)]
    );
    // Per forum: the media channel keeps the default.
    select_forum(&mut app, MEDIA);
    assert_eq!(
        forum_view(&app, MEDIA).archived_filter,
        ArchivedFilter::Active
    );
    let effects = set_filter(&mut app, ArchivedFilter::All);
    let written = saved(&effects).pop().expect("saved again");
    assert_eq!(
        written.forum_filters.entries(),
        [
            (MEDIA, ArchivedFilter::All),
            (FORUM, ArchivedFilter::Archived)
        ]
    );
    // A new session and a restart read it back.
    app.apply(gateway("READY", ready_d()));
    // `READY` replaces the channels; the forum and the media channel come back with it.
    app.channels.by_id.insert(FORUM, in_guild(CHANNEL_FORUM));
    app.channels.by_id.insert(MEDIA, in_guild(CHANNEL_MEDIA));
    assert_eq!(
        forum_view(&app, FORUM).archived_filter,
        ArchivedFilter::Archived
    );
    let restarted = loaded_app(LocalSettings::join(
        app.machine.settings.clone().expect("loaded"),
        written.clone(),
    ));
    assert_eq!(
        forum_view(&restarted, FORUM).archived_filter,
        ArchivedFilter::Archived
    );
    assert_eq!(
        forum_view(&restarted, MEDIA).archived_filter,
        ArchivedFilter::All
    );

    // Back to the default: the forum leaves the stored list.
    select_forum(&mut app, MEDIA);
    let effects = set_filter(&mut app, ArchivedFilter::Active);
    let written = saved(&effects).pop().expect("saved again");
    assert_eq!(
        written.forum_filters.entries(),
        [(FORUM, ArchivedFilter::Archived)]
    );
    // A deleted forum's choice goes, and the file is written.
    let mut gone = serde_json::to_value(app.channels.by_id[&FORUM].clone()).expect("channel");
    gone["guild_id"] = json!(GUILD.to_string());
    let effects = app.apply(gateway("CHANNEL_DELETE", gone));
    let written = saved(&effects).pop().expect("saved after the delete");
    assert!(written.forum_filters.entries().is_empty());
}

#[test]
fn forum_filters_capped_most_recent_first() {
    let mut filters = ForumFilters::default();
    let count = u64::try_from(FORUM_FILTERS_MAX).expect("small") + 10;
    for id in 1..=count {
        filters.set(Snowflake(id), ArchivedFilter::All);
    }
    assert_eq!(filters.entries().len(), FORUM_FILTERS_MAX);
    assert_eq!(
        filters.entries()[0],
        (Snowflake(count), ArchivedFilter::All)
    );
    assert_eq!(
        filters.get(Snowflake(1)),
        ArchivedFilter::Active,
        "the oldest went"
    );
    // Choosing again moves a forum to the front; the default removes it.
    filters.set(Snowflake(50), ArchivedFilter::Archived);
    assert_eq!(
        filters.entries()[0],
        (Snowflake(50), ArchivedFilter::Archived)
    );
    assert_eq!(filters.entries().len(), FORUM_FILTERS_MAX);
    filters.set(Snowflake(50), ArchivedFilter::Active);
    assert_eq!(filters.entries().len(), FORUM_FILTERS_MAX - 1);
    assert_eq!(filters.get(Snowflake(50)), ArchivedFilter::Active);
    for filter in [
        ArchivedFilter::Active,
        ArchivedFilter::Archived,
        ArchivedFilter::All,
    ] {
        assert_eq!(ArchivedFilter::from_stored(filter.stored()), Some(filter));
    }
    assert_eq!(ArchivedFilter::from_stored("sideways"), None);
}
