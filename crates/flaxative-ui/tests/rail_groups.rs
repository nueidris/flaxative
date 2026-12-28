//! The rail grouped by account (multi-instance spec §6.1, plan Task 20): one group per
//! account in rail order, labelled by host (by username when two accounts share an
//! instance), the add button from two accounts on, a click in another group bringing that
//! account forward first, and the marks of an account that is not fine (spec §6.4). With one
//! account the rail is today's.
//!
//! The scenes of the task are screenshot tests of `tests/screenshots.rs`, where the suite
//! looks for every golden (`tests/screenshot_suite.rs`).

use std::sync::Arc;

use flaxative_core::machine::{AccountBrief, AccountHealth};
use flaxative_core::media_urls::Avatar;
use flaxative_core::selectors::DmAvatar;
use flaxative_core::selectors::accounts::home_mentions;
use flaxative_core::{
    AccountKey, AddGuildAction, AddGuildStep, App, ClientAction, ClientEvent, ClientSnapshot,
    CoreEvent, UserAction,
};
use flaxative_ui::app::TestDaemon;
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::images::{ImageError, ImageLoader, ImageState, LoadedImage};
use flaxative_ui::screens::main::{self, RailModel, rail_model};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::{Services, UiMessage};
use flaxative_video::FrameBus;
use iced::futures::future::BoxFuture;
use iced::{Point, mouse};
use tokio::sync::{mpsc, watch};

mod common;
mod headless;

use common::{
    ADA, GUILD, app_with_history, app_with_history_on, app_with_unread_dms, client_with, demo2_app,
    rejected, second_world_app,
};
use headless::Harness;

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// A shell booted on `client`, with what it sends.
struct Booted {
    daemon: TestDaemon,
    sent: mpsc::Receiver<ClientEvent>,
    _snapshots: watch::Sender<Arc<ClientSnapshot>>,
}

impl Booted {
    fn new(client: ClientSnapshot) -> Self {
        let (snapshots_tx, snapshots) = watch::channel(Arc::new(client));
        let (events, sent) = mpsc::channel(256);
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        let daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
        let mut booted = Self {
            daemon,
            sent,
            _snapshots: snapshots_tx,
        };
        // What booting sent is not what the tests are about.
        let _ = booted.drain();
        booted
    }

    fn show(&mut self, client: ClientSnapshot) {
        self.daemon.update(UiMessage::Snapshot(Arc::new(client)));
    }

    /// The events sent since the last call, but the member list's row window, which the
    /// shell tells each account shown on its own (member list ranges, #195).
    fn drain(&mut self) -> Vec<ClientEvent> {
        let mut sent = Vec::new();
        while let Ok(event) = self.sent.try_recv() {
            if !matches!(
                event,
                ClientEvent::Account(
                    _,
                    flaxative_core::CoreEvent::User(
                        flaxative_core::UserAction::MemberListViewport { .. }
                    )
                )
            ) {
                sent.push(event);
            }
        }
        sent
    }
}

/// charlie on the fixtures' instance, with #general open.
fn first() -> App {
    app_with_history(Vec::new())
}

/// `sent` is `expected` (`ClientEvent` has no `PartialEq`: compared as written out).
#[track_caller]
fn assert_sent(sent: Vec<ClientEvent>, expected: Vec<ClientEvent>) {
    assert_eq!(format!("{sent:?}"), format!("{expected:?}"));
}

fn labels(rail: &RailModel) -> Vec<Option<(String, Option<String>)>> {
    rail.groups
        .iter()
        .map(|group| group.label.clone())
        .collect()
}

/// With one account the rail is the one the store on its own draws: one group, in front,
/// no label, no add button.
#[test]
fn one_account_rail_model_is_todays() {
    let app = first();
    let rail = rail_model(&client_with(vec![app.clone()], 0));
    assert_eq!(rail, RailModel::solo(&app));
    assert!(!rail.add_button);
    assert!(!rail.grouped());
    assert_eq!(labels(&rail), vec![None]);
}

#[test]
fn favorites_visibility_is_account_scoped_and_hidden_replay_cannot_route() {
    use fluxer_proto::prefs::{FavoriteChannelEdit, SyncedPreferences};
    use fluxer_proto::{GatewayEvent, UserSettings};

    let mut hidden = first();
    let mut visible = second_world_app();
    for (app, on) in [(&mut hidden, false), (&mut visible, true)] {
        let mut prefs = SyncedPreferences::default();
        prefs.accessibility.show_favorites = Some(on);
        assert!(prefs.favorites.apply_channel(&FavoriteChannelEdit {
            channel_id: common::GENERAL.to_string(),
            guild_id: GUILD.to_string(),
            favorite: true,
        }));
        app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
            UserSettings::from(serde_json::json!({"synced_preferences": prefs.encode()})),
        )));
    }
    // Make the hidden account's current route distinct from its first favorite.
    common::user(&mut hidden, UserAction::SelectGuild(None));
    let route = (hidden.ui.selected_guild, hidden.ui.selected_channel);
    let favorites = hidden.user_settings.queue.prefs().unwrap().favorites.clone();
    assert_eq!(route.0, None);
    assert!(favorites.channels.iter().any(|channel|
        channel.channel_id == common::GENERAL.to_string()));
    let two = || vec![hidden.clone(), visible.clone()];
    for front in [0, 1] {
        let rail = rail_model(&client_with(two(), front));
        assert!(!rail.groups[0].show_favorites);
        assert!(rail.groups[1].show_favorites);
    }
    assert!(!RailModel::solo(&hidden).groups[0].show_favorites);

    // Both kinds of stale favorite presses from another group are refused even before
    // an account transition. The next same-front snapshot must not replay either press.
    for message in [
        main::Message::SelectFavorites,
        main::Message::SelectFavoriteChannel(common::GENERAL),
    ] {
        let mut booted = Booted::new(client_with(two(), 1));
        booted.daemon.update(UiMessage::Main(main::Message::InAccount(
            key(1),
            Box::new(message),
        )));
        assert!(booted.drain().is_empty(), "hidden press must not bring A to front");
        assert_eq!(booted.daemon.shown(), key(2));
        booted.show(client_with(two(), 1));
        assert!(booted.drain().is_empty(), "no deferred action");
        assert_eq!(booted.daemon.shown(), key(2));
        let (_, account) = booted.daemon.client().accounts.iter()
            .find(|(listed, _)| *listed == key(1)).unwrap();
        assert_eq!((account.ui.selected_guild, account.ui.selected_channel), route);
        assert_eq!(account.user_settings.queue.prefs().unwrap().favorites, favorites);
    }

    // Separate race: the entry was genuinely visible when the shell accepted the
    // click. A subsequent A-front snapshot hides it, so the replay must not route,
    // but the already accepted account transition remains in effect.
    let mut shown_a = hidden.clone();
    let mut prefs = shown_a.user_settings.queue.prefs().unwrap().clone();
    prefs.accessibility.show_favorites = Some(true);
    shown_a.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        UserSettings::from(serde_json::json!({"synced_preferences": prefs.encode()})),
    )));
    let before_hide = || vec![shown_a.clone(), visible.clone()];
    assert!(rail_model(&client_with(before_hide(), 1)).groups[0].show_favorites);
    for message in [
        main::Message::SelectFavorites,
        main::Message::SelectFavoriteChannel(common::GENERAL),
    ] {
        let mut booted = Booted::new(client_with(before_hide(), 1));
        booted.daemon.update(UiMessage::Main(main::Message::InAccount(
            key(1),
            Box::new(message),
        )));
        assert_sent(booted.drain(),
            vec![ClientEvent::Client(ClientAction::BringToFront(key(1)))]);
        booted.show(client_with(two(), 0));
        assert!(booted.drain().is_empty(), "newly hidden replay cannot route or roll back");
        assert_eq!(booted.daemon.shown(), key(1));
        let account = booted.daemon.app();
        assert_eq!((account.ui.selected_guild, account.ui.selected_channel), route);
        assert_eq!(account.user_settings.queue.prefs().unwrap().favorites, favorites);
    }
}

/// One group per account, in rail order, each labelled by its instance's host; two accounts
/// on one instance are told apart by their usernames, the host in the tooltip. Only the
/// front group shows what is selected. The client's account list, when it names an
/// account, gives its label and health.
#[test]
fn groups_in_rail_order_with_labels() {
    let snapshot = client_with(
        vec![
            first(),
            second_world_app(),
            demo2_app(),
            app_with_history_on("https://www.third.example:8443/", Vec::new()),
        ],
        1,
    );
    let rail = rail_model(&snapshot);
    let keys: Vec<AccountKey> = rail.groups.iter().map(|group| group.key).collect();
    assert_eq!(keys, vec![key(1), key(2), key(3), key(4)]);
    assert_eq!(
        labels(&rail),
        vec![
            Some(("charlie".to_owned(), Some("fluxer.example".to_owned()))),
            Some(("elsewhere.example".to_owned(), None)),
            Some(("dora".to_owned(), Some("fluxer.example".to_owned()))),
            Some(("third.example:8443".to_owned(), None)),
        ]
    );
    let fronts: Vec<bool> = rail.groups.iter().map(|group| group.front).collect();
    assert_eq!(fronts, vec![false, true, false, false]);
    assert_eq!(rail.front().map(|group| group.key), Some(key(2)));
    // The first account has #general of its guild open, but it is not in front.
    let charlie = &rail.groups[0];
    assert!(!charlie.home.selected);
    assert!(charlie.guilds.iter().all(|guild| !guild.selected));
    assert!(!charlie.guilds.is_empty());
    // The front one shows its selection.
    assert!(rail.groups[1].guilds.iter().any(|guild| guild.selected));

    // What the client lists comes first.
    let mut listed = snapshot;
    Arc::make_mut(&mut listed.machine).accounts = vec![AccountBrief {
        key: key(2),
        label: "listed".to_owned(),
        tooltip: Some("as the client names it".to_owned()),
        health: AccountHealth::Unreachable,
        collapsed: false,
    }];
    let rail = rail_model(&listed);
    assert_eq!(
        rail.groups[1].label,
        Some((
            "listed".to_owned(),
            Some("as the client names it".to_owned())
        ))
    );
    assert_eq!(rail.groups[1].health, AccountHealth::Unreachable);
    assert_eq!(
        rail.groups[0].label,
        Some(("charlie".to_owned(), Some("fluxer.example".to_owned())))
    );
}

/// "Add an account" ends the rail from two accounts on, never with one (spec §6.3).
#[test]
fn add_button_only_from_two_accounts() {
    assert!(!rail_model(&client_with(vec![first()], 0)).add_button);
    assert!(rail_model(&client_with(vec![first(), second_world_app()], 0)).add_button);
    assert!(
        rail_model(&client_with(
            vec![first(), second_world_app(), demo2_app()],
            2
        ))
        .add_button
    );

    // Its click starts adding an account on the front account's instance.
    let mut booted = Booted::new(client_with(vec![first(), second_world_app()], 1));
    booted
        .daemon
        .update(UiMessage::Main(main::Message::AddAccount));
    let sent = booted.drain();
    assert_sent(
        sent,
        vec![ClientEvent::Client(ClientAction::StartAdding {
            instance: Some(url::Url::parse("https://elsewhere.example/").expect("a URL")),
        })],
    );
}

/// A click in the group of an account that is not in front brings that account to the
/// front, then does what was clicked there; a click in the front group is the shown
/// account's as before. What only the view does waits until the account is shown.
#[test]
fn click_in_other_group_fronts_then_acts() {
    let two = || vec![first(), second_world_app()];
    let mut booted = Booted::new(client_with(two(), 0));

    // A real click on the second group's DM button, under its label.
    let mut harness = Harness::new();
    let mut frame = harness.frame(booted.daemon.view());
    let placed = harness.placed(&mut frame);
    let (_, label) = placed
        .iter()
        .find(|(text, _)| text.starts_with("elsew"))
        .unwrap_or_else(|| panic!("the second group's label is drawn: {placed:?}"));
    let home = Point::new(36.0, label.y + label.height + 6.0 + 24.0);
    let published = harness.click(&mut frame, home, mouse::Button::Left);
    drop(frame);
    assert!(
        published.iter().any(|message| matches!(
            message,
            UiMessage::Main(main::Message::InAccount(to, inner))
                if *to == key(2) && **inner == main::Message::SelectGuild(None)
        )),
        "the click is the second account's: {published:?}"
    );
    for message in published {
        booted.daemon.update(message);
    }
    assert_sent(
        booted.drain(),
        vec![
            ClientEvent::Client(ClientAction::BringToFront(key(2))),
            ClientEvent::Account(key(2), CoreEvent::User(UserAction::SelectGuild(None))),
        ],
    );

    // A guild of the other group opens there.
    booted
        .daemon
        .update(UiMessage::Main(main::Message::InAccount(
            key(2),
            Box::new(main::Message::SelectGuild(Some(GUILD))),
        )));
    assert_sent(
        booted.drain(),
        vec![
            ClientEvent::Client(ClientAction::BringToFront(key(2))),
            ClientEvent::Account(key(2), CoreEvent::User(UserAction::OpenGuild(GUILD))),
        ],
    );

    // The pointer over another account's item does nothing.
    booted
        .daemon
        .update(UiMessage::Main(main::Message::InAccount(
            key(2),
            Box::new(main::Message::Hover(main::media::Hovered::Guild(GUILD))),
        )));
    assert!(booted.drain().is_empty());

    // "Create or join a community" of the other group: the account comes forward, and the
    // dialog opens there once it is shown.
    booted
        .daemon
        .update(UiMessage::Main(main::Message::InAccount(
            key(2),
            Box::new(main::Message::AddGuild(
                main::modals::add_guild::Message::Open,
            )),
        )));
    assert_sent(
        booted.drain(),
        vec![ClientEvent::Client(ClientAction::BringToFront(key(2)))],
    );
    // A snapshot from before the switch changes nothing.
    booted.show(client_with(two(), 0));
    assert!(booted.drain().is_empty());
    booted.show(client_with(two(), 1));
    assert_eq!(booted.daemon.shown(), key(2));
    assert_sent(
        booted.drain(),
        vec![ClientEvent::Account(
            key(2),
            CoreEvent::User(UserAction::AddGuild(AddGuildAction::Open(
                AddGuildStep::Landing,
            ))),
        )],
    );
    // Done once.
    booted.show(client_with(two(), 1));
    assert!(booted.drain().is_empty());

    // In the front group, a click is the shown account's, as with one account.
    booted
        .daemon
        .update(UiMessage::Main(main::Message::SelectGuild(None)));
    assert_sent(
        booted.drain(),
        vec![ClientEvent::Account(
            key(2),
            CoreEvent::User(UserAction::SelectGuild(None)),
        )],
    );
}

/// #1387: a click in the front group right after a click in another group, before the
/// snapshot with that account in front arrives, brings the front group's account back and
/// acts there: the last click wins. The front group's clicks carry their account too.
#[test]
fn front_group_click_right_after_another_group_wins() {
    let two = || vec![first(), second_world_app()];
    let mut booted = Booted::new(client_with(two(), 0));

    // A real click on the front group's DM button is wrapped with its account.
    let mut harness = Harness::new();
    let mut frame = harness.frame(booted.daemon.view());
    let placed = harness.placed(&mut frame);
    let (_, label) = placed
        .iter()
        .find(|(text, _)| text.starts_with("fluxer."))
        .unwrap_or_else(|| panic!("the first group's label is drawn: {placed:?}"));
    let home = Point::new(36.0, label.y + label.height + 6.0 + 24.0);
    let published = harness.click(&mut frame, home, mouse::Button::Left);
    drop(frame);
    assert!(
        published.iter().any(|message| matches!(
            message,
            UiMessage::Main(main::Message::InAccount(to, inner))
                if *to == key(1) && **inner == main::Message::SelectGuild(None)
        )),
        "the click is the first account's: {published:?}"
    );
    for message in published {
        booted.daemon.update(message);
    }
    // In front already: as with one account.
    assert_sent(
        booted.drain(),
        vec![ClientEvent::Account(
            key(1),
            CoreEvent::User(UserAction::SelectGuild(None)),
        )],
    );

    // A guild of the second group, then at once one of the front group, still drawn in
    // front.
    for to in [key(2), key(1)] {
        booted
            .daemon
            .update(UiMessage::Main(main::Message::InAccount(
                to,
                Box::new(main::Message::SelectGuild(Some(GUILD))),
            )));
    }
    assert_sent(
        booted.drain(),
        vec![
            ClientEvent::Client(ClientAction::BringToFront(key(2))),
            ClientEvent::Account(key(2), CoreEvent::User(UserAction::OpenGuild(GUILD))),
            ClientEvent::Client(ClientAction::BringToFront(key(1))),
            ClientEvent::Account(key(1), CoreEvent::User(UserAction::OpenGuild(GUILD))),
        ],
    );
    // The snapshots of both switches come; then a front-group click is plain again.
    booted.show(client_with(two(), 1));
    booted.show(client_with(two(), 0));
    assert!(booted.drain().is_empty());
    booted
        .daemon
        .update(UiMessage::Main(main::Message::InAccount(
            key(1),
            Box::new(main::Message::SelectGuild(None)),
        )));
    assert_sent(
        booted.drain(),
        vec![ClientEvent::Account(
            key(1),
            CoreEvent::User(UserAction::SelectGuild(None)),
        )],
    );
}

/// #1323: the pointer on a guild icon preloads, after the same rest as a channel row, the
/// channel a click on it would open (`GuildListItem.tsx`, `useChannelHoverPreload`).
#[test]
fn guild_icon_hover_preloads_the_channel_it_would_open() {
    let app = first();
    let channel = flaxative_core::keynav::guild_open_channel(&app, GUILD).expect("a channel");
    assert_eq!(
        Some(channel),
        app.ui.selected_channel,
        "#general, open last"
    );
    let mut local = flaxative_ui::Local::default();
    for (message, hovered) in [
        (
            main::Message::Hover(main::media::Hovered::Guild(GUILD)),
            true,
        ),
        (
            main::Message::Unhover(main::media::Hovered::Guild(GUILD)),
            false,
        ),
    ] {
        let actions = main::update(&mut local, message, &app);
        assert!(
            matches!(
                actions.as_slice(),
                [UserAction::HoverChannelRow { channel_id, hovered: h }]
                    if *channel_id == channel && *h == hovered
            ),
            "{actions:?}"
        );
    }
}

/// The DM button of a group that is not in front carries its account's total mention count
/// (spec §6.1): `home_mentions`, the mentions of the DMs its rail lists (plan Task 17; a
/// guild's mentions are on the guild's icon). In front it carries the DMs' mentions, as
/// today.
///
/// The two counts differ for a blocked user's DM, which the rail does not list (review of
/// PR #1383): ada is blocked here, so her two mentions are not in the non-front count.
#[test]
fn non_front_home_shows_total_mentions() {
    let unblocked = app_with_unread_dms();
    let rail = rail_model(&client_with(vec![second_world_app(), unblocked.clone()], 0));
    assert_eq!(
        rail.groups[1].home.mentions, 3,
        "two from ada, one from grace"
    );
    assert_eq!(rail.groups[1].home_mentions, 3);

    let mut mentioned = unblocked;
    block(&mut mentioned, ADA);
    let total = home_mentions(&mentioned);
    assert_eq!(total, 1, "grace's mention: ada's DM is not on the rail");
    let solo = RailModel::solo(&mentioned);
    assert_eq!(
        solo.groups[0].home.mentions, 3,
        "today's DM button counts every DM"
    );

    let rail = rail_model(&client_with(vec![second_world_app(), mentioned.clone()], 0));
    let group = &rail.groups[1];
    assert!(!group.front);
    assert_eq!(group.home_mentions, total);
    assert_eq!(group.home.mentions, total);
    assert!(!group.rail_dms.is_empty(), "its unread DMs are listed");

    let rail = rail_model(&client_with(vec![second_world_app(), mentioned.clone()], 1));
    assert_eq!(rail.groups[1].home, solo.groups[0].home);
}

/// `app`'s user blocks `user` (the gateway's `RELATIONSHIP_ADD` of type 2).
fn block(app: &mut App, user: u64) {
    let d = serde_json::json!({
        "id": user.to_string(),
        "type": 2,
        "user": {
            "id": user.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": null,
            "avatar": null,
            "avatar_color": null,
            "flags": 0,
        },
        "since": "2026-11-12T08:00:00.000Z",
        "nickname": null,
    });
    let event =
        fluxer_proto::GatewayEvent::from_dispatch("RELATIONSHIP_ADD", d).expect("a relationship");
    app.apply(CoreEvent::Gateway(event));
}

/// The images of every group of the rail are asked for, not only the shown account's (review
/// of PR #1383): the guild icons and the unread DMs' avatars of an account that is not in
/// front are loading as soon as the window shows the grouped rail.
#[test]
fn other_groups_images_are_requested() {
    let client = client_with(vec![second_world_app(), app_with_unread_dms()], 0);
    let rail = rail_model(&client);
    let group = &rail.groups[1];
    assert!(!group.front);
    let mut wanted: Vec<url::Url> = group
        .guilds
        .iter()
        .filter_map(|guild| guild.icon.as_ref().map(|icon| icon.still.clone()))
        .collect();
    let icons = wanted.len();
    assert!(icons > 0, "the other account's guild has an icon");
    for dm in &group.rail_dms {
        if let DmAvatar::User(Avatar::Remote(image)) = &dm.avatar {
            wanted.push(image.still.clone());
        }
    }
    assert!(wanted.len() > icons, "ada's avatar is remote");

    let (_snapshots_tx, snapshots) = watch::channel(Arc::new(client));
    let (events, _sent) = mpsc::channel(256);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.images = Some(Arc::new(Pending));
    let daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
    let images = &daemon.local().media.images;
    for url in &wanted {
        assert_eq!(
            images.state(url),
            ImageState::Loading,
            "{url} of the group not in front"
        );
    }
}

/// Never answers.
struct Pending;

impl ImageLoader for Pending {
    fn load(&self, _url: url::Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(iced::futures::future::pending())
    }
}

/// A group whose token was rejected has only its DM button (spec §6.4), with its health.
#[test]
fn rejected_group_has_only_home() {
    let rail = rail_model(&client_with(
        vec![first(), rejected(app_with_unread_dms())],
        0,
    ));
    let group = &rail.groups[1];
    assert_eq!(group.health, AccountHealth::Rejected);
    assert!(group.rail_dms.is_empty());
    assert!(group.guilds.is_empty());
    assert_ne!(rail.groups[0].health, AccountHealth::Rejected);
    assert!(!rail.groups[0].guilds.is_empty());
}

// ---------------------------------------------------------------------------------------
// Collapsing a group (#1576)

/// `snapshot` with the client's list naming every account, those of `collapsed` collapsed,
/// as `Client::briefs` gives them.
fn with_collapsed(mut snapshot: ClientSnapshot, collapsed: &[AccountKey]) -> ClientSnapshot {
    let rail = rail_model(&snapshot);
    let briefs = rail
        .groups
        .iter()
        .map(|group| {
            let (label, tooltip) = group.label.clone().expect("a grouped rail");
            AccountBrief {
                key: group.key,
                label,
                tooltip,
                health: group.health,
                collapsed: collapsed.contains(&group.key),
            }
        })
        .collect();
    Arc::make_mut(&mut snapshot.machine).accounts = briefs;
    snapshot
}

/// A collapsed group is its label and DM button: its unread DMs, its guilds and its "+" are
/// gone, and the DM button carries their badge, the unread pill and the sum of the mentions
/// it hides (here the one in the fixtures' #general of the hidden "Forked" guild).
#[test]
fn collapsed_group_is_label_and_dm_button_with_the_hidden_badge() {
    let open = rail_model(&with_collapsed(
        client_with(vec![second_world_app(), first()], 0),
        &[],
    ));
    let hidden = &open.groups[1];
    assert!(!hidden.collapsed);
    assert_eq!(hidden.home.mentions, 0, "no DM mentions");
    let guild_mentions: u32 = hidden.guilds.iter().map(|guild| guild.mentions).sum();
    assert_eq!(guild_mentions, 1, "the mention in Forked's #general");
    assert!(hidden.guilds.iter().any(|guild| guild.unread));

    let rail = rail_model(&with_collapsed(
        client_with(vec![second_world_app(), first()], 0),
        &[key(2)],
    ));
    let group = &rail.groups[1];
    assert!(group.collapsed);
    assert!(group.guilds.is_empty());
    assert!(group.rail_dms.is_empty());
    assert!(group.home.unread);
    assert_eq!(group.home.mentions, 1);
    assert_eq!(group.label, hidden.label);
    // The other group is as it was.
    assert_eq!(rail.groups[0], open.groups[0]);

    // DM mentions and guild mentions add up: ada's two, grace's one, Forked's two.
    let rail = rail_model(&with_collapsed(
        client_with(vec![second_world_app(), app_with_unread_dms()], 0),
        &[key(2)],
    ));
    assert_eq!(rail.groups[1].home.mentions, 5);
    assert!(rail.groups[1].home.unread);

    // The front group collapses too; nothing of it shows selected.
    let rail = rail_model(&with_collapsed(
        client_with(vec![first(), second_world_app()], 0),
        &[key(1)],
    ));
    assert!(rail.groups[0].front && rail.groups[0].collapsed);
    assert!(rail.groups[0].guilds.is_empty());
}

/// With one account there is no label, so nothing collapses, whatever the list says.
#[test]
fn one_account_never_collapses() {
    let app = first();
    let mut snapshot = client_with(vec![app.clone()], 0);
    Arc::make_mut(&mut snapshot.machine).accounts = vec![AccountBrief {
        key: key(1),
        label: "fluxer.example".to_owned(),
        tooltip: None,
        health: AccountHealth::Online,
        collapsed: true,
    }];
    let rail = rail_model(&snapshot);
    assert_eq!(rail, RailModel::solo(&app));
    assert!(!rail.groups[0].collapsed);
}

/// What the rail draws left of the content, from the second group's label down: the texts
/// and where.
fn second_group_texts(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, UiMessage>,
) -> Vec<String> {
    let placed = harness.placed(frame);
    let label_y = placed
        .iter()
        .find(|(text, _)| text.starts_with("fluxer."))
        .map(|(_, bounds)| bounds.y)
        .unwrap_or_else(|| panic!("the second group's label is drawn: {placed:?}"));
    placed
        .into_iter()
        .filter(|(_, bounds)| bounds.x < 72.0 && bounds.y >= label_y)
        .map(|(text, _)| text)
        .collect()
}

/// Drawn, a collapsed group shows nothing of what it hides: no guild, no "+", only its
/// label and its DM button's badge.
#[test]
fn collapsed_group_draws_no_hidden_item() {
    let mut harness = Harness::new();
    let open = Booted::new(with_collapsed(
        client_with(vec![second_world_app(), first()], 0),
        &[],
    ));
    let mut frame = harness.frame(open.daemon.view());
    let expanded = second_group_texts(&mut harness, &mut frame);
    drop(frame);
    assert!(
        expanded.iter().any(|text| text == "F"),
        "Forked's acronym: {expanded:?}"
    );

    let closed = Booted::new(with_collapsed(
        client_with(vec![second_world_app(), first()], 0),
        &[key(2)],
    ));
    let mut frame = harness.frame(closed.daemon.view());
    let collapsed = second_group_texts(&mut harness, &mut frame);
    assert!(!collapsed.iter().any(|text| text == "F"), "{collapsed:?}");
    assert!(
        collapsed.iter().any(|text| text == "1"),
        "the hidden mention: {collapsed:?}"
    );
    assert!(
        collapsed.len() < expanded.len(),
        "{collapsed:?} against {expanded:?}"
    );
    // The label stays focusable, the first group's too.
    assert!(harness.has_focusable(&mut frame, "key-press:rail-group-label-a1"));
    assert!(harness.has_focusable(&mut frame, "key-press:rail-group-label-a2"));
}

/// A click on a group's label collapses it, or expands a collapsed one: the client is told
/// for that account, which does not come to the front. The tooltip says what a press does.
#[test]
fn click_on_label_toggles_without_fronting() {
    let two = || client_with(vec![first(), second_world_app()], 0);
    for (collapsed, then, tip) in [
        (&[][..], true, "Collapse"),
        (&[key(2)][..], false, "Expand"),
    ] {
        let mut booted = Booted::new(with_collapsed(two(), collapsed));
        let mut harness = Harness::new();
        let mut frame = harness.frame(booted.daemon.view());
        let placed = harness.placed(&mut frame);
        let (_, label) = placed
            .iter()
            .find(|(text, _)| text.starts_with("elsew"))
            .unwrap_or_else(|| panic!("the second group's label is drawn: {placed:?}"));
        let at = label.center();
        harness.event(
            &mut frame,
            at,
            &iced::Event::Mouse(mouse::Event::CursorMoved { position: at }),
        );
        // (iced's tooltip overlay does not list its text to an operation: the card is there;
        // its text, ending with `tip`, is `guild_rail`'s unit test.)
        assert!(
            harness.overlay(&mut frame).is_some(),
            "the tooltip ({tip}) is open"
        );
        let published = harness.click(&mut frame, at, mouse::Button::Left);
        drop(frame);
        assert_eq!(
            format!("{published:?}"),
            format!(
                "{:?}",
                vec![UiMessage::Main(main::Message::SetRailCollapsed {
                    key: key(2),
                    collapsed: then,
                })]
            ),
        );
        for message in published {
            booted.daemon.update(message);
        }
        assert_sent(
            booted.drain(),
            vec![ClientEvent::Client(ClientAction::SetCollapsed {
                key: key(2),
                collapsed: then,
            })],
        );
        assert_eq!(booted.daemon.shown(), key(1), "the front stays");
    }
}

fn key_press(named: iced::keyboard::key::Named, code: iced::keyboard::key::Code) -> iced::Event {
    use iced::keyboard;
    iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(named),
        modified_key: keyboard::Key::Named(named),
        physical_key: keyboard::key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

/// Runs `operation` over the frame to its end, as iced's runtime runs a widget task: an
/// operation that chains another (`focus_next`, `focus_previous`) runs that one too.
fn run_through(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, UiMessage>,
    operation: impl iced::advanced::widget::Operation<()> + 'static,
) {
    use iced::advanced::widget::operation::Outcome;
    let mut operation: Box<dyn iced::advanced::widget::Operation<()>> = Box::new(operation);
    loop {
        harness.operate_with(frame, operation.as_mut());
        match operation.finish() {
            Outcome::Chain(next) => operation = next,
            _ => break,
        }
    }
}

fn focused_id(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, UiMessage>,
) -> Option<iced::widget::Id> {
    harness.run(
        frame,
        iced::advanced::widget::operation::focusable::find_focused(),
    )
}

fn is_toggle(message: &UiMessage) -> bool {
    matches!(
        message,
        UiMessage::Main(main::Message::SetRailCollapsed { .. })
    )
}

/// From the keyboard: Shift+Tab from the composer walks back into the rail, to the last
/// group's label, then the one above; Tab from a label goes back to the composer (the shell's
/// Tab, a label being no text input). Enter or Space on a focused label toggles its group
/// (not a key repeat, not with a modifier); nothing happens while it does not hold the
/// focus.
#[test]
fn keyboard_reaches_and_toggles_the_labels() {
    use iced::advanced::widget::operation::focusable;
    use iced::keyboard::key::{Code, Named};
    let booted = Booted::new(with_collapsed(
        client_with(vec![first(), second_world_app()], 0),
        &[key(1)],
    ));
    let mut harness = Harness::new();
    let mut frame = harness.frame(booted.daemon.view());
    let nowhere = Point::new(600.0, 300.0);
    let composer = iced::widget::Id::new(flaxative_ui::widgets::composer::EDITOR_ID);

    // Not focused: Enter does nothing.
    let published = harness.event(&mut frame, nowhere, &key_press(Named::Enter, Code::Enter));
    assert!(!published.iter().any(is_toggle), "{published:?}");

    // In the composer, Shift+Tab (`focus_previous`) until a label: the last group's first.
    run_through(&mut harness, &mut frame, focusable::focus(composer.clone()));
    assert_eq!(focused_id(&mut harness, &mut frame), Some(composer.clone()));
    let mut walked = Vec::new();
    for _ in 0..6 {
        run_through(&mut harness, &mut frame, focusable::focus_previous());
        let id = focused_id(&mut harness, &mut frame);
        walked.push(id.clone());
        if id == Some(main::rail_label_id(key(2))) {
            break;
        }
    }
    assert_eq!(
        walked.last().cloned().flatten(),
        Some(main::rail_label_id(key(2))),
        "Shift+Tab from the composer: {walked:?}"
    );
    // The label is a button to the shell, not a text input: Tab goes to the composer, and
    // the shortcuts without a modifier stay on.
    let focus = harness
        .run(&mut frame, flaxative_ui::keybinds::focused())
        .expect("a focus");
    assert_eq!(focus, flaxative_ui::keybinds::Focus::Nothing);
    let context =
        flaxative_ui::keybinds::context(booted.daemon.app(), booted.daemon.local(), focus, false);
    assert_eq!(
        flaxative_ui::keybinds::tab(&context, true),
        flaxative_ui::keybinds::Tab::Composer
    );

    // Space collapses the focused group; a key repeat, or one with a modifier, does nothing.
    let published = harness.event(&mut frame, nowhere, &key_press(Named::Space, Code::Space));
    assert_eq!(
        format!("{published:?}"),
        format!(
            "{:?}",
            vec![UiMessage::Main(main::Message::SetRailCollapsed {
                key: key(2),
                collapsed: true,
            })]
        ),
    );
    let mut repeat = key_press(Named::Space, Code::Space);
    let mut ctrl = key_press(Named::Enter, Code::Enter);
    for (event, change) in [(&mut repeat, 0), (&mut ctrl, 1)] {
        if let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            repeat, modifiers, ..
        }) = event
        {
            if change == 0 {
                *repeat = true;
            } else {
                *modifiers = iced::keyboard::Modifiers::CTRL;
            }
        }
    }
    assert!(
        !harness
            .event(&mut frame, nowhere, &repeat)
            .iter()
            .any(is_toggle)
    );
    assert!(
        !harness
            .event(&mut frame, nowhere, &ctrl)
            .iter()
            .any(is_toggle)
    );

    // Shift+Tab again: the first group's label; Enter expands it.
    run_through(&mut harness, &mut frame, focusable::focus_previous());
    assert_eq!(
        focused_id(&mut harness, &mut frame),
        Some(main::rail_label_id(key(1)))
    );
    let published = harness.event(&mut frame, nowhere, &key_press(Named::Enter, Code::Enter));
    assert_eq!(
        format!("{published:?}"),
        format!(
            "{:?}",
            vec![UiMessage::Main(main::Message::SetRailCollapsed {
                key: key(1),
                collapsed: false,
            })]
        ),
    );
}

/// A press anywhere ends a label's keyboard focus and its ring, also one a widget before it
/// takes (the first group's community icon, which captures the press before the second
/// group's label sees it), and a touch.
#[test]
fn any_press_ends_the_labels_focus() {
    use iced::advanced::widget::operation::focusable;
    let booted = Booted::new(with_collapsed(
        client_with(vec![first(), second_world_app()], 0),
        &[],
    ));
    let mut harness = Harness::new();
    let mut frame = harness.frame(booted.daemon.view());
    let placed = harness.placed(&mut frame);
    let (_, community) = placed
        .iter()
        .find(|(text, bounds)| text == "F" && bounds.x < 72.0)
        .unwrap_or_else(|| panic!("Forked's acronym in the first group: {placed:?}"));
    let community = community.center();
    let label = main::rail_label_id(key(2));
    let finger = iced::touch::Finger(0);
    for press in [
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        iced::Event::Touch(iced::touch::Event::FingerPressed {
            id: finger,
            position: community,
        }),
    ] {
        run_through(&mut harness, &mut frame, focusable::focus(label.clone()));
        assert_eq!(focused_id(&mut harness, &mut frame), Some(label.clone()));
        harness.event(&mut frame, community, &press);
        assert_eq!(focused_id(&mut harness, &mut frame), None, "{press:?}");
        // Let go, so the next press starts clean.
        harness.event(
            &mut frame,
            community,
            &iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        );
        harness.event(
            &mut frame,
            community,
            &iced::Event::Touch(iced::touch::Event::FingerLost {
                id: finger,
                position: community,
            }),
        );
    }
}

/// A tap on a label toggles its group, as a click does.
#[test]
fn tap_on_label_toggles() {
    let booted = Booted::new(with_collapsed(
        client_with(vec![first(), second_world_app()], 0),
        &[],
    ));
    let mut harness = Harness::new();
    let mut frame = harness.frame(booted.daemon.view());
    let placed = harness.placed(&mut frame);
    let (_, label) = placed
        .iter()
        .find(|(text, _)| text.starts_with("elsew"))
        .unwrap_or_else(|| panic!("the second group's label: {placed:?}"));
    let at = label.center();
    let finger = iced::touch::Finger(1);
    let mut published = harness.event(
        &mut frame,
        at,
        &iced::Event::Touch(iced::touch::Event::FingerPressed {
            id: finger,
            position: at,
        }),
    );
    published.extend(harness.event(
        &mut frame,
        at,
        &iced::Event::Touch(iced::touch::Event::FingerLifted {
            id: finger,
            position: at,
        }),
    ));
    assert_eq!(
        format!("{published:?}"),
        format!(
            "{:?}",
            vec![UiMessage::Main(main::Message::SetRailCollapsed {
                key: key(2),
                collapsed: true,
            })]
        ),
    );
}

/// While the quick switcher (or a modal) is over the rail, the labels take no key and Tab
/// does not reach them: Enter and Space are that layer's.
#[test]
fn labels_take_no_key_under_an_open_layer() {
    use iced::advanced::widget::operation::focusable;
    use iced::keyboard::key::{Code, Named};
    let mut front = first();
    front.apply(CoreEvent::User(UserAction::Switcher(
        flaxative_core::SwitcherAction::Toggle,
    )));
    assert!(front.switcher.open);
    let booted = Booted::new(with_collapsed(
        client_with(vec![front, second_world_app()], 0),
        &[],
    ));
    let mut harness = Harness::new();
    let mut frame = harness.frame(booted.daemon.view());
    assert!(!harness.has_focusable(&mut frame, "key-press:rail-group-label-a1"));
    assert!(!harness.has_focusable(&mut frame, "key-press:rail-group-label-a2"));
    run_through(
        &mut harness,
        &mut frame,
        focusable::focus(main::rail_label_id(key(1))),
    );
    assert_eq!(focused_id(&mut harness, &mut frame), None);
    let published = harness.event(
        &mut frame,
        Point::new(600.0, 300.0),
        &key_press(Named::Enter, Code::Enter),
    );
    assert!(!published.iter().any(is_toggle), "{published:?}");
}

/// A rejected group is its DM button alone already: its label offers no toggle (not
/// focusable, a click does nothing), and a collapsed state is not applied to it.
#[test]
fn rejected_groups_label_is_no_toggle() {
    let snapshot = with_collapsed(
        client_with(vec![first(), rejected(app_with_unread_dms())], 0),
        &[key(2)],
    );
    let rail = rail_model(&snapshot);
    assert_eq!(rail.groups[1].health, AccountHealth::Rejected);
    assert!(!rail.groups[1].collapsed);
    let booted = Booted::new(snapshot);
    let mut harness = Harness::new();
    let mut frame = harness.frame(booted.daemon.view());
    assert!(harness.has_focusable(&mut frame, "key-press:rail-group-label-a1"));
    assert!(!harness.has_focusable(&mut frame, "key-press:rail-group-label-a2"));
    // The labels: the rail's 14 px high captions, top down.
    let placed = harness.placed(&mut frame);
    let mut labels: Vec<_> = placed
        .iter()
        .filter(|(_, bounds)| bounds.x < 72.0 && (bounds.height - 14.0).abs() < 0.5)
        .collect();
    labels.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    let (_, label) = labels
        .get(1)
        .unwrap_or_else(|| panic!("the second group's label: {placed:?}"));
    let published = harness.click(&mut frame, label.center(), mouse::Button::Left);
    assert!(!published.iter().any(is_toggle), "{published:?}");
}

const READY_CHARLES: &str = include_str!("../../../fixtures/gateway/ready.json");
const READY_OTTO: &str = include_str!("../../../fixtures/worlds/second/ready.json");

/// A client as storage loads it (`flaxative-core`'s own): charles on the first world (`a1`)
/// and otto on the second (`a2`, in front), each with its cached `READY` and a token, the
/// account list `stored`.
fn loaded_client(stored: Option<flaxative_core::AccountsStored>) -> flaxative_core::Client {
    use flaxative_core::{AccountLocal, AccountRecord, AccountsStored, ClientLoad, CoreConfig};
    let instances = [
        url::Url::parse("http://127.0.0.1:4567/").expect("instance URL"),
        url::Url::parse("http://localhost:4568/").expect("instance URL"),
    ];
    let readies: Vec<fluxer_proto::ReadyPayload> = [READY_CHARLES, READY_OTTO]
        .iter()
        .map(|fixture| {
            let frame: serde_json::Value = serde_json::from_str(fixture).expect("a frame");
            serde_json::from_value(frame["d"].clone()).expect("a READY")
        })
        .collect();
    let stored = stored.unwrap_or_else(|| AccountsStored {
        accounts: readies
            .iter()
            .zip(&instances)
            .enumerate()
            .map(|(index, (ready, instance))| AccountRecord {
                key: key(u32::try_from(index + 1).expect("two")),
                instance: instance.clone(),
                user_id: Some(ready.user.id),
                username: Some(ready.user.username.clone()),
                avatar: ready.user.avatar.clone(),
                collapsed: false,
            })
            .collect(),
        front: Some(key(2)),
        next_key: 3,
        last_instance: None,
    });
    let accounts = readies
        .into_iter()
        .zip(&instances)
        .enumerate()
        .map(|(index, (ready, instance))| flaxative_core::LoadedAccount {
            key: key(u32::try_from(index + 1).expect("two")),
            token: Some(secrecy::SecretString::from(
                "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
            )),
            local: AccountLocal::new(instance.clone()),
            cached_ready: Some(Box::new(ready)),
            token_unreadable: false,
        })
        .collect();
    let mut settings =
        flaxative_core::persist::LocalSettings::new(uuid::Uuid::from_u128(7), String::new());
    settings.instance_url = instances[0].clone();
    let load = ClientLoad {
        machine: settings.split().0,
        stored,
        accounts,
    };
    flaxative_core::Client::from_load(CoreConfig::new(instances[0].clone()), load).0
}

/// The collapsed state is kept: a press on the label, through the shell and the client,
/// saves the account list with the group collapsed, and a client loaded from that list
/// (the next start) draws the group collapsed, its guild hidden.
#[test]
fn collapsed_group_survives_a_restart() {
    let mut client = loaded_client(None);
    let mut booted = Booted::new(client.snapshot());
    let rail = rail_model(&client.snapshot());
    assert!(rail.groups.iter().all(|group| !group.collapsed));
    assert!(!rail.groups[0].guilds.is_empty());

    let mut harness = Harness::new();
    let mut frame = harness.frame(booted.daemon.view());
    let placed = harness.placed(&mut frame);
    let (_, label) = placed
        .iter()
        .find(|(text, _)| text.starts_with("127.0.0"))
        .unwrap_or_else(|| panic!("the first group's label is drawn: {placed:?}"));
    let published = harness.click(&mut frame, label.center(), mouse::Button::Left);
    drop(frame);
    for message in published {
        booted.daemon.update(message);
    }
    let mut saved = None;
    for event in booted.drain() {
        for (_, effect) in client.apply(event) {
            if let flaxative_core::Effect::Persist(flaxative_core::PersistOp::SaveAccounts(list)) =
                effect
            {
                saved = Some(list);
            }
        }
    }
    let saved = saved.expect("the account list is saved");
    assert_eq!(
        saved
            .accounts
            .iter()
            .map(|record| record.collapsed)
            .collect::<Vec<_>>(),
        vec![true, false]
    );
    assert_eq!(client.front(), Some(key(2)), "the front stays");
    assert!(rail_model(&client.snapshot()).groups[0].collapsed);

    // The next start.
    let restarted = loaded_client(Some(saved));
    let rail = rail_model(&restarted.snapshot());
    assert!(rail.groups[0].collapsed);
    assert!(rail.groups[0].guilds.is_empty());
    assert!(!rail.groups[1].collapsed);
    let booted = Booted::new(restarted.snapshot());
    let mut frame = harness.frame(booted.daemon.view());
    let placed = harness.placed(&mut frame);
    let label_y = |prefix: &str| {
        placed
            .iter()
            .find(|(text, _)| text.starts_with(prefix))
            .map(|(_, bounds)| bounds.y)
            .unwrap_or_else(|| panic!("{prefix}: {placed:?}"))
    };
    let (first_label, second_label) = (label_y("127.0.0"), label_y("localhos"));
    // Between the two labels: the DM button alone (a 48 px box), no guild.
    assert!(
        second_label - first_label < 48.0 + 2.0 * 6.0 + 2.0 + 30.0,
        "{first_label} .. {second_label}"
    );
}
