//! The member list's viewport and its row-level hover (Member cosmetics plan Task 24; spec
//! §7, §5.9): the rows' heights as drawn ([`member_list::row_height`]), the rows within the
//! viewport ± one screen ([`member_list::visible_rows`]), the screen asking for images only
//! for those, and a row's hover playing its avatar.

use flaxative_core::{App, Avatar, CoreEvent};
use flaxative_ui::Local;
use flaxative_ui::screens::main::member_list::{self, GameBlock, ListKind, MemberViewport};
use flaxative_ui::screens::main::{self, MemberGroupModel, MemberModel, media};
use fluxer_proto::{Snowflake, UserStatus};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{ADA, CHARLIE, GENERAL, GUILD, app_with_history, dispatch};

const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const MEDIA: &str = "https://fluxer.forked.io/media";
/// The first of the made-up members of [`thousand_members`].
const FIRST: u64 = 1_554_250_000_000_000_000;
const MANY: u64 = 1_000;

fn member(user: u64, custom_status: bool, game: Option<GameBlock>) -> MemberModel {
    MemberModel {
        user_id: Snowflake(user),
        name: format!("member {user}"),
        status: UserStatus::Online,
        owner: false,
        role_color: None,
        bot: false,
        avatar: Avatar::Default(0),
        custom_status: custom_status.then(|| flaxative_core::presence::CustomStatusView {
            text: Some("away".to_owned()),
            emoji: None,
            expires_at: None,
        }),
        game,
        cosmetics: None,
    }
}

fn group(label: &str, members: Vec<MemberModel>) -> MemberGroupModel {
    MemberGroupModel {
        label: label.to_owned(),
        count: members.len() as u64,
        members,
        icon: None,
    }
}

fn playing(clock: bool) -> Option<GameBlock> {
    Some(GameBlock {
        name: "Example Quest".to_owned(),
        clock: clock.then(|| "1:47:31".to_owned()),
        since: None,
        icon: None,
        key: flaxative_core::games::groups::PlayKey::of("Example Quest", None),
    })
}

/// Player `i`'s game: a game of their own, so that each has a card of their own (#1536).
fn own_game(i: u64) -> Option<GameBlock> {
    let name = format!("Example Game {i}");
    Some(GameBlock {
        key: flaxative_core::games::groups::PlayKey::of(&name, None),
        name,
        clock: Some("1:47:31".to_owned()),
        since: None,
        icon: None,
    })
}

#[test]
fn row_heights_as_drawn() {
    // 4 px padding above and below: the avatar (32) beside the name (20); the name and a
    // custom status (14) under it; the game's line (14) under those (§7.8), clock or not. A
    // community's row has one line at most (member list ranges spec §5.2): with both, the
    // status keeps it. A group DM's has both lines.
    let height = |member: &MemberModel, kind| member_list::row_height(member, kind);
    for kind in [ListKind::Community, ListKind::GroupDm] {
        assert_eq!(height(&member(1, false, None), kind), 40.0);
        assert_eq!(height(&member(1, true, None), kind), 42.0);
        assert_eq!(height(&member(1, false, playing(true)), kind), 42.0);
        assert_eq!(height(&member(1, false, playing(false)), kind), 42.0);
    }
    assert_eq!(
        height(&member(1, true, playing(true)), ListKind::Community),
        42.0
    );
    assert_eq!(
        height(&member(1, true, playing(false)), ListKind::Community),
        42.0
    );
    assert_eq!(
        height(&member(1, true, playing(true)), ListKind::GroupDm),
        56.0
    );
    assert_eq!(
        height(&member(1, true, playing(false)), ListKind::GroupDm),
        56.0
    );
}

#[test]
fn visible_rows_cover_viewport_plus_one_screen() {
    // A group DM's column (a community's slots: `member_list_slots.rs`).
    // Two groups: a header (32 px) then rows, everything 2 px apart, after the Activity
    // section of the 10 players (§7.8), each of a game of their own (#1536): its header (32),
    // 3 cards of 60 px 8 px apart, and "Show all (10)" (8 + 28): 264 px. "Playing": 10 rows
    // of 42 px (the name and the game's line); "Online": 40 rows of 40 px.
    let playing_rows = (0..10).map(|i| member(i, false, own_game(i))).collect();
    let online_rows = (10..50).map(|i| member(i, false, None)).collect();
    let groups = vec![group("Playing", playing_rows), group("Online", online_rows)];
    assert_eq!(member_list::activity_height(&groups, false), 264.0);
    // Row tops: the first group's header at 266, its rows at 300 + 44 i (i < 10); the
    // second header at 740, its rows at 774 + 42 j (j = i - 10). The whole list is
    // 772 + 40 * 42 + 8 = 2460.
    assert_eq!(
        member_list::list_height(&groups, ListKind::GroupDm, false),
        2460.0
    );
    let top = |i: usize| {
        if i < 10 {
            300.0 + 44.0 * i as f32
        } else {
            774.0 + 42.0 * (i - 10) as f32
        }
    };
    let height = |i: usize| if i < 10 { 42.0 } else { 40.0 };
    let expected = |offset: f32, screen: f32| -> Vec<usize> {
        (0..50)
            .filter(|&i| top(i) + height(i) >= offset - screen && top(i) <= offset + 2.0 * screen)
            .collect()
    };
    let rows = |offset_y: f32, height: f32| -> Vec<usize> {
        member_list::visible_rows(
            &groups,
            ListKind::GroupDm,
            MemberViewport { offset_y, height },
            false,
        )
        .collect()
    };

    // At the top, 300 px high: the first screen and the next, nothing above.
    assert_eq!(rows(0.0, 300.0), expected(0.0, 300.0));
    // Row 7's top (608) is past 600.
    assert_eq!(rows(0.0, 300.0), (0..7).collect::<Vec<_>>());
    // In the middle: one screen above, the screen, one screen below, across the header.
    assert_eq!(rows(816.0, 300.0), expected(816.0, 300.0));
    let middle = rows(816.0, 300.0);
    assert_eq!(middle.first(), Some(&4), "{middle:?}");
    assert_eq!(middle.last(), Some(&25), "{middle:?}");
    // At the bottom: the last rows; an offset past the end (a list that has shrunk since)
    // counts from the last screen.
    assert_eq!(rows(2160.0, 300.0), expected(2160.0, 300.0));
    assert_eq!(rows(99_999.0, 300.0), rows(2160.0, 300.0));
    assert_eq!(rows(2160.0, 300.0).last(), Some(&49));
    // No viewport yet: the first screen, as tall as a tall window's list.
    assert_eq!(
        member_list::visible_rows(&groups, ListKind::GroupDm, MemberViewport::default(), false),
        0..50
    );
    // Nothing to show, or a broken viewport: no panic.
    assert_eq!(
        member_list::visible_rows(&[], ListKind::GroupDm, MemberViewport::default(), false),
        0..0
    );
    let broken = MemberViewport {
        offset_y: f32::NAN,
        height: f32::INFINITY,
    };
    assert_eq!(
        member_list::visible_rows(&groups, ListKind::GroupDm, broken, false),
        0..50
    );
}

/// [`MANY`] more online members in the fixture's list: ids from [`FIRST`], each with an
/// avatar of its own.
fn thousand_members() -> App {
    let mut app = app_with_history(Vec::new());
    let items: Vec<Value> = std::iter::once(json!({"group": {"id": "online", "count": MANY}}))
        .chain((0..MANY).map(|i| {
            let id = (FIRST + i).to_string();
            let user = json!({
                "id": id,
                "username": format!("member{i:04}"),
                "discriminator": "0000",
                "global_name": format!("Member {i:04}"),
                "avatar": format!("{i:016x}"),
                "bot": false,
                "system": false,
                "flags": 0,
            });
            json!({"member": {
                "user": user,
                "nick": null,
                "avatar": null,
                "roles": [],
                "joined_at": "2026-10-02T18:04:11.000Z",
                "mute": false,
                "deaf": false,
                "presence": {"user": {"id": id}, "status": "online", "custom_status": null},
            }})
        }))
        .collect();
    let frame = json!({
        "op": 0,
        "t": "GUILD_MEMBER_LIST_UPDATE",
        "d": {
            "guild_id": GUILD.0.to_string(),
            "id": GENERAL.0.to_string(),
            "channel_id": GENERAL.0.to_string(),
            "member_count": MANY,
            "online_count": MANY,
            "groups": [{"id": "online", "count": MANY}],
            "ops": [{"op": "SYNC", "range": [0, MANY], "items": items}],
        },
    });
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    app
}

/// The member avatars the screen asks for (still), as member numbers from [`FIRST`].
fn member_avatars(app: &App, local: &Local) -> Vec<u64> {
    let model = main::model_with(app, &local.member_list);
    let (still, _) = media::wanted(&model, app, local);
    let mut members: Vec<u64> = still
        .iter()
        .filter_map(|url| {
            let path = url.path().strip_prefix("/media/avatars/")?;
            let user: u64 = path.split('/').next()?.parse().ok()?;
            user.checked_sub(FIRST).filter(|i| *i < MANY)
        })
        .collect();
    members.sort_unstable();
    members
}

#[test]
fn wanted_requests_only_rows_near_viewport() {
    let app = thousand_members();
    let model = main::model(&app);
    let groups = &common::whole_list(&app);
    let rows: Vec<Snowflake> = groups
        .iter()
        .flat_map(|group| group.members.iter().map(|member| member.user_id))
        .collect();
    let made_up = |range: std::ops::Range<usize>| -> Vec<u64> {
        rows[range]
            .iter()
            .filter_map(|user| user.0.checked_sub(FIRST).filter(|i| *i < MANY))
            .collect()
    };
    assert!(made_up(0..rows.len()).len() == MANY as usize, "{groups:?}");

    // Not scrolled yet: the first screen and the next only.
    let mut local = Local::default();
    let kind = model.members.as_ref().expect("the member list").kind();
    assert_eq!(kind, ListKind::Community);
    let range = member_list::visible_rows(groups, kind, MemberViewport::default(), false);
    assert_eq!(range.start, 0);
    assert!(range.len() < 100, "{range:?}");
    assert_eq!(member_avatars(&app, &local), made_up(range));

    // Scrolled to the middle of the list, 800 px high: the rows from a screen above to a
    // screen below (2 400 px of 44 px slots: about 55), and none of the others.
    let viewport = MemberViewport {
        offset_y: 21_000.0,
        height: 800.0,
    };
    let _ = main::update(
        &mut local,
        main::Message::MemberListScrolled(viewport),
        &app,
    );
    assert_eq!(local.member_list.viewport(), viewport);
    let range = member_list::visible_rows(groups, kind, viewport, false);
    assert!((54..=57).contains(&range.len()), "{range:?}");
    let middle = member_avatars(&app, &local);
    assert_eq!(middle, made_up(range));
    // Row 500 is at about 22 000 px; the first and last are far away.
    assert!(middle.contains(&500), "{middle:?}");
    assert!(
        !middle.contains(&0) && !middle.contains(&(MANY - 1)),
        "{middle:?}"
    );
    // The images of the user area and the rest of the screen are still asked for.
    let (still, _) = media::wanted(&model, &app, &local);
    assert!(
        still
            .iter()
            .any(|url| url.as_str().contains(&CHARLIE.to_string()))
    );

    // Another channel with the same members: the list's scrollable keeps its offset and
    // tells nothing (iced does not report a viewport equal to its last), so the rows asked
    // for are still the ones on screen (review of PR #1463, finding 1).
    let mut elsewhere = app.clone();
    elsewhere.ui.selected_channel = Some(Snowflake(GENERAL.0 + 1));
    assert_eq!(local.member_list.viewport(), viewport);
    let elsewhere_rows = member_avatars(&elsewhere, &local);
    assert!(elsewhere_rows.contains(&500), "{elsewhere_rows:?}");
    assert!(!elsewhere_rows.contains(&0), "{elsewhere_rows:?}");
}

fn fixture_app() -> App {
    let mut app = app_with_history(Vec::new());
    app.apply(CoreEvent::Gateway(dispatch(MEMBER_LIST)));
    app
}

fn animated(app: &App, local: &Local) -> Vec<String> {
    let model = main::model_with(app, &local.member_list);
    media::wanted(&model, app, local)
        .1
        .into_iter()
        .map(String::from)
        .collect()
}

/// Charlie's `a_` avatar in the member list (the user area's is the same URL).
fn charlie_animated() -> String {
    format!("{MEDIA}/avatars/{CHARLIE}/a_6d0f3b1e2c4a5978.webp?size=160&animated=true")
}

#[test]
fn row_hover_animates_the_avatar() {
    let app = fixture_app();
    let mut local = Local::default();
    assert_eq!(animated(&app, &local), Vec::<String>::new());

    // The pointer on charlie's row, not on his avatar: it plays.
    local
        .media
        .hover(media::Hovered::MemberRow(Snowflake(CHARLIE)));
    assert!(local.media.is_row_hovered(Snowflake(CHARLIE)));
    assert!(!local.media.is_row_hovered(Snowflake(ADA)));
    assert_eq!(animated(&app, &local), [charlie_animated()]);
    // The row is not "hovered" as the other targets are: a hover elsewhere (the avatar
    // inside the row, the user area) leaves it hovered.
    assert_eq!(local.media.hovered, None);
    local
        .media
        .hover(media::Hovered::Member(Snowflake(CHARLIE)));
    assert_eq!(animated(&app, &local), [charlie_animated()]);
    local
        .media
        .unhover(media::Hovered::Member(Snowflake(CHARLIE)));
    assert!(local.media.is_row_hovered(Snowflake(CHARLIE)));
    assert_eq!(animated(&app, &local), [charlie_animated()]);

    // The avatar alone (the row's exit arrived first) still plays, as before.
    local
        .media
        .unhover(media::Hovered::MemberRow(Snowflake(CHARLIE)));
    local
        .media
        .hover(media::Hovered::Member(Snowflake(CHARLIE)));
    assert!(local.media.is_row_hovered(Snowflake(CHARLIE)));
    assert_eq!(animated(&app, &local), [charlie_animated()]);
}

#[test]
fn leaving_the_row_stops_it() {
    let app = fixture_app();
    let mut local = Local::default();
    local
        .media
        .hover(media::Hovered::MemberRow(Snowflake(CHARLIE)));
    assert_eq!(animated(&app, &local), [charlie_animated()]);

    // An exit from another row that arrives after this entry changes nothing.
    local
        .media
        .unhover(media::Hovered::MemberRow(Snowflake(ADA)));
    assert_eq!(animated(&app, &local), [charlie_animated()]);

    local
        .media
        .unhover(media::Hovered::MemberRow(Snowflake(CHARLIE)));
    assert!(!local.media.is_row_hovered(Snowflake(CHARLIE)));
    assert_eq!(animated(&app, &local), Vec::<String>::new());

    // The window losing the focus ends the row's hover too.
    local
        .media
        .hover(media::Hovered::MemberRow(Snowflake(CHARLIE)));
    local.media.unhover_all();
    assert_eq!(animated(&app, &local), Vec::<String>::new());

    // Through the main screen's messages, as the row's mouse area sends them.
    let _ = main::update(
        &mut local,
        main::Message::Hover(media::Hovered::MemberRow(Snowflake(CHARLIE))),
        &app,
    );
    assert_eq!(animated(&app, &local), [charlie_animated()]);
    let _ = main::update(
        &mut local,
        main::Message::Unhover(media::Hovered::MemberRow(Snowflake(CHARLIE))),
        &app,
    );
    assert_eq!(animated(&app, &local), Vec::<String>::new());
}

/// The layout checks: they lay views out with iced's renderer.
mod layout {
    use super::*;
    use flaxative_core::notif_settings::Clock;
    use flaxative_ui::UiMessage;
    use fluxer_proto::{GatewayEvent, Timestamp};
    use iced::{Point, Rectangle, mouse};

    use super::headless::Harness;

    const WINDOW: iced::Size = iced::Size::new(1280.0, 800.0);
    const PRESENCE_ACTIVITY: &str =
        include_str!("../../../fixtures/gateway/presence_update_activity.json");
    const PRESENCE_ACTIVITY_CUSTOM: &str =
        include_str!("../../../fixtures/gateway/presence_update_activity_and_custom_status.json");
    /// 2026-11-21T19:00:00Z, 30 minutes after the fixtures' start.
    const T0: i64 = 1_795_287_600_000;

    fn presence(app: &mut App, fixture: &str, edit: impl FnOnce(&mut Value)) {
        let mut frame: Value = serde_json::from_str(fixture).expect("fixture frame");
        edit(&mut frame["d"]);
        let event =
            GatewayEvent::from_dispatch("PRESENCE_UPDATE", frame["d"].clone()).expect("a presence");
        app.apply(CoreEvent::Gateway(event));
    }

    fn placed(app: &App) -> Vec<(String, Rectangle)> {
        let local = Local::default();
        let mut harness = Harness::sized(WINDOW);
        let mut frame = harness.frame(flaxative_ui::view(app, &local));
        harness.placed(&mut frame)
    }

    /// The top of the member list's header that starts with `label`.
    fn header_y(placed: &[(String, Rectangle)], label: &str) -> f32 {
        placed
            .iter()
            .find(|(shown, bounds)| shown.starts_with(label) && bounds.x > WINDOW.width - 264.0)
            .unwrap_or_else(|| panic!("no {label:?} header in {placed:?}"))
            .1
            .y
    }

    /// Ada's row model, as the list builds it.
    fn ada(app: &App) -> MemberModel {
        main::model(app)
            .members
            .iter()
            .flat_map(|members| members.members().cloned().collect::<Vec<_>>())
            .find(|member| member.user_id == Snowflake(ADA))
            .expect("ada's row")
    }

    /// Ada's row, between the "Online" and "Offline" headers, is as tall as
    /// [`member_list::row_height`] says, with each of the row's shapes.
    #[test]
    fn row_height_is_the_drawn_height() {
        let ts = |ms| Timestamp::from_unix_millis(ms).expect("a timestamp");
        let shapes: [(&str, Option<&str>, bool); 4] = [
            ("two lines", None, false),
            ("custom status", Some(PRESENCE_ACTIVITY_CUSTOM), true),
            ("playing", Some(PRESENCE_ACTIVITY), false),
            (
                "playing with a status",
                Some(PRESENCE_ACTIVITY_CUSTOM),
                false,
            ),
        ];
        let mut heights = Vec::new();
        for (shape, fixture, status_only) in shapes {
            let mut app = fixture_app();
            app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
            if let Some(fixture) = fixture {
                presence(&mut app, fixture, |d| {
                    if status_only {
                        d["activities"] = Value::Array(Vec::new());
                    }
                });
            }
            let placed = placed(&app);
            let drawn = header_y(&placed, "Offline") - header_y(&placed, "Online");
            // The header (32 px) and the row's 44 px slot, whatever the row's own height
            // (member list ranges spec §5.1).
            let row = member_list::row_height(&ada(&app), ListKind::Community);
            assert_eq!(drawn, 32.0 + 44.0, "{shape}");
            heights.push(row);
        }
        // The game's line is as tall as the custom status's (§7.8): a game alone and a
        // custom status alone make rows of the same height; with both, the status keeps the
        // line (spec §5.2).
        assert_eq!(heights, [40.0, 42.0, 42.0, 42.0], "{heights:?}");
    }

    /// The row's mouse area: the pointer on charlie's name (not his avatar) enters his row,
    /// moving away leaves it.
    #[test]
    fn the_row_is_a_hover_target() {
        let app = fixture_app();
        let local = Local::default();
        let mut harness = Harness::sized(WINDOW);
        let mut frame = harness.frame(flaxative_ui::view(&app, &local));
        let placed = harness.placed(&mut frame);
        let name = placed
            .iter()
            .find(|(shown, bounds)| shown == "Charlie" && bounds.x > WINDOW.width - 264.0)
            .expect("charlie's name in the member list")
            .1;
        let moved = |at: Point| iced::Event::Mouse(mouse::Event::CursorMoved { position: at });
        let at = name.center();
        let entered = harness.event(&mut frame, at, &moved(at));
        let row = media::Hovered::MemberRow(Snowflake(CHARLIE));
        let is = |messages: &[UiMessage], wanted: &str| {
            messages
                .iter()
                .any(|message| format!("{message:?}").contains(wanted))
        };
        assert!(is(&entered, &format!("Hover({row:?})")), "{entered:?}");
        // The name is not the avatar: the avatar's own target is not entered.
        assert!(!is(&entered, "Hover(Member("), "{entered:?}");
        let away = Point::new(10.0, 10.0);
        let left = harness.event(&mut frame, away, &moved(away));
        assert!(is(&left, &format!("Unhover({row:?})")), "{left:?}");
    }

    /// The list changes under a still pointer (a member above comes online): the row that
    /// was hovered leaves its hover and the row now under the pointer enters it, as its rows
    /// are keyed by user (review of PR #1463, finding 2).
    #[test]
    fn a_reordered_row_leaves_its_hover() {
        let app = fixture_app();
        let local = Local::default();
        let (a, b, c) = (Snowflake(FIRST), Snowflake(FIRST + 1), Snowflake(FIRST + 2));
        let groups = |members: &[Snowflake]| {
            vec![group(
                "Online",
                members
                    .iter()
                    .map(|user| member(user.0, false, None))
                    .collect(),
            )]
        };
        let list = |groups: &[MemberGroupModel]| {
            main::member_list::view_groups(
                &app,
                groups,
                ListKind::Community,
                &local.media,
                &local.fonts,
                &local.member_list,
                None,
                None,
            )
        };
        let moved = |at: Point| iced::Event::Mouse(mouse::Event::CursorMoved { position: at });
        let is = |messages: &[main::Message], wanted: &str| {
            messages
                .iter()
                .any(|message| format!("{message:?}").contains(wanted))
        };

        let mut harness = Harness::sized(WINDOW);
        let before = groups(&[a, b, c]);
        let mut frame = harness.frame(list(&before));
        // The second row (b): the header (8 + 32), a's slot (44), then b's.
        let at = Point::new(150.0, 8.0 + 32.0 + 44.0 + 22.0);
        let entered = harness.event(&mut frame, at, &moved(at));
        let hover = |user| format!("Hover({:?})", media::Hovered::MemberRow(user));
        let unhover = |user| format!("Unhover({:?})", media::Hovered::MemberRow(user));
        assert!(is(&entered, &hover(b)), "{entered:?}");

        // x comes online above a: a is now under the pointer, b one row below.
        let after = groups(&[Snowflake(FIRST + 3), a, b, c]);
        let mut frame = harness.frame_after(list(&after), frame.into_tree());
        let redrawn = harness.event(&mut frame, at, &moved(at));
        assert!(is(&redrawn, &unhover(b)), "{redrawn:?}");
        assert!(is(&redrawn, &hover(a)), "{redrawn:?}");
    }

    /// The list's scrollable tells where it is when it is scrolled.
    #[test]
    fn scrolling_tells_the_viewport() {
        let app = thousand_members();
        let local = Local::default();
        let mut harness = Harness::sized(WINDOW);
        let mut frame = harness.frame(flaxative_ui::view(&app, &local));
        let at = Point::new(WINDOW.width - 100.0, 400.0);
        let scrolled = harness.event(
            &mut frame,
            at,
            &iced::Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -500.0 },
            }),
        );
        let viewport = scrolled
            .iter()
            .find_map(|message| match message {
                UiMessage::Main(main::Message::MemberListScrolled(viewport)) => Some(*viewport),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no MemberListScrolled in {scrolled:?}"));
        assert!(viewport.offset_y > 0.0, "{viewport:?}");
        assert!(
            viewport.height > 0.0 && viewport.height <= WINDOW.height,
            "{viewport:?}"
        );
    }
}
