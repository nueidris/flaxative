//! A community's member list as a virtual list over a row window (member list ranges spec
//! §5.3–§5.7, §9; plan Task 8): the model holds the rows near the viewport and never the whole
//! list, the view draws only the render window between two spaces, the rows the client does
//! not hold are placeholders, the content's height does not depend on what is loaded, the
//! Activity section draws on rows 0–99, a list that fits its window is drawn as the column
//! was, and a group DM's list is unchanged. The lists are built here from generated members,
//! sent as the server sends them (`GUILD_MEMBER_LIST_UPDATE` with `SYNC` ops for the rows
//! held).

use std::ops::Range;

use flaxative_core::{App, Avatar, CoreEvent};
use flaxative_ui::Local;
use flaxative_ui::screens::main::member_list::{self, ListKind, MemberViewport, windowed};
use flaxative_ui::screens::main::{
    self, MemberGroupModel, MemberListModel, MemberModel, Members, RowModel, media,
};
use fluxer_proto::{Snowflake, UserStatus};
use iced::{Point, Rectangle, Size, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{GENERAL, GUILD, dispatch};
use headless::Harness;

/// The first generated member's user id; member `k` is `FIRST + k`, named "Member {k:05}".
const FIRST: u64 = 1_554_270_000_000_000_000;
/// The first generated banner's id; member `k` wears banner `PLATE + k`.
const PLATE: u64 = 1_560_000_000_000_200_000;
/// The member list alone: its width, and a window's height.
const LIST: Size = Size::new(264.0, 800.0);

/// The 6,000-row list: "Online" (2,998 members) at row 0, "Offline" (3,000) at row 2,999.
const SIX_THOUSAND: [(&str, u64); 2] = [("online", 2_998), ("offline", 3_000)];

/// Where `row` of `groups` is: the group's index and, for a member row, its member number
/// over the whole list (`None` for a header).
fn locate(groups: &[(&str, u64)], row: u64) -> Option<(usize, Option<u64>)> {
    let mut header = 0;
    let mut before = 0;
    for (index, (_, count)) in groups.iter().enumerate() {
        if *count == 0 {
            continue;
        }
        if row == header {
            return Some((index, None));
        }
        if row <= header + count {
            return Some((index, Some(before + row - header - 1)));
        }
        header += count + 1;
        before += count;
    }
    None
}

/// The item the server sends for `row`: a group, or member `k` (online in every group but
/// "offline"), wearing banner `PLATE + k`, playing "Example Quest" when `row` is in `games`.
fn item(groups: &[(&str, u64)], row: u64, games: &[u64]) -> Value {
    let (group, member) = locate(groups, row).expect("a row of the list");
    let (id, count) = groups[group];
    let Some(k) = member else {
        return json!({"group": {"id": id, "count": count}});
    };
    let user_id = (FIRST + k).to_string();
    let status = if id == "offline" { "offline" } else { "online" };
    let activities: Vec<Value> = if games.contains(&row) {
        vec![json!({"type": 0, "name": "Example Quest"})]
    } else {
        Vec::new()
    };
    json!({"member": {
        "user": {
            "id": user_id, "username": format!("member{k:05}"), "discriminator": "0000",
            "global_name": format!("Member {k:05}"), "avatar": format!("{k:016x}"),
            "bot": false, "system": false, "flags": 0,
        },
        "nick": null, "avatar": null, "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z", "mute": false, "deaf": false,
        "cosmetics": {
            "nameplate": {"id": (PLATE + k).to_string(), "asset": format!("{k:08x}")},
            "name_font": null,
        },
        "presence": {
            "user": {"id": user_id}, "status": status, "custom_status": null,
            "activities": activities,
        },
    }})
}

/// "Forked" (cosmetics on, #general open) with a server list of `groups`, holding the rows of
/// `held` (inclusive ranges), the rows of `games` playing a game.
fn list_app(groups: &[(&str, u64)], held: &[(u64, u64)], games: &[u64]) -> App {
    let mut app = common::cosmetics::cosmetics_app(&[]);
    let total: u64 = groups.iter().map(|(_, count)| count).sum();
    // The server's ranges are at most 100 rows each.
    let ops: Vec<Value> = held
        .iter()
        .flat_map(|&(start, end)| {
            (start..=end)
                .step_by(100)
                .map(move |from| (from, (from + 99).min(end)))
        })
        .map(|(start, end)| {
            let items: Vec<Value> = (start..=end).map(|row| item(groups, row, games)).collect();
            json!({"op": "SYNC", "range": [start, end], "items": items})
        })
        .collect();
    let frame = json!({
        "op": 0,
        "t": "GUILD_MEMBER_LIST_UPDATE",
        "d": {
            "guild_id": GUILD.0.to_string(),
            "id": GENERAL.0.to_string(),
            "channel_id": GENERAL.0.to_string(),
            "member_count": total,
            "online_count": total,
            "groups": groups
                .iter()
                .map(|(id, count)| json!({"id": id, "count": count}))
                .collect::<Vec<_>>(),
            "ops": ops,
        },
    })
    .to_string();
    app.apply(CoreEvent::Gateway(dispatch(&frame)));
    // As the client gets rows past the first page: the viewport over them is reported, its
    // ranges settle, and the server's `SYNC` then arrives (the core keeps only the rows of
    // the ranges it asked for).
    let deep = held.iter().filter(|(_, end)| *end > 99);
    let first = deep.clone().map(|(start, _)| (*start).max(100)).min();
    let last = deep.map(|(_, end)| *end).max();
    if let (Some(first), Some(last)) = (first, last) {
        let effects = app.apply(CoreEvent::User(
            flaxative_core::UserAction::MemberListViewport {
                guild_id: GUILD,
                channel_id: GENERAL,
                first,
                last,
                buffer: 1,
            },
        ));
        for effect in effects {
            if let flaxative_core::Effect::Schedule { id, after } = effect
                && after == flaxative_core::member_list::SETTLE_AFTER
            {
                app.apply(CoreEvent::Timer(id));
            }
        }
        app.apply(CoreEvent::Gateway(dispatch(&frame)));
    }
    app
}

/// The list state scrolled to `viewport`.
fn at(viewport: MemberViewport) -> member_list::State {
    let mut state = member_list::State::default();
    state.scrolled(viewport);
    state
}

/// `app`'s community list as the screen builds it for `state`.
fn community(app: &App, state: &member_list::State) -> MemberListModel {
    match main::model_with(app, state).members {
        Some(Members::Community(list)) => list,
        other => panic!("not a community's list: {other:?}"),
    }
}

/// The viewport `height` high whose top is `row`'s top.
fn viewport_at(list: &MemberListModel, row: u64, height: f32) -> MemberViewport {
    MemberViewport {
        offset_y: list.metrics(false).row_top(row),
        height,
    }
}

/// The member number of a generated member's row.
fn number(member: &MemberModel) -> u64 {
    member.user_id.0 - FIRST
}

#[test]
fn the_model_is_bounded_by_the_viewport() {
    let app = list_app(&SIX_THOUSAND, &[(0, 99), (2_950, 3_049)], &[]);
    let top = community(&app, &member_list::State::default());
    assert_eq!(top.headers.len(), 2);
    assert_eq!(top.counts, [2_998, 3_000]);
    assert_eq!(top.metrics(false).total_rows(), 6_000);
    let bound = 3 * (1_000_f32 / 32.0).ceil() as usize + 2;
    for offset_y in [0.0, 1_000.0, 131_000.0, 263_000.0, 1.0e9] {
        let viewport = MemberViewport {
            offset_y,
            height: 1_000.0,
        };
        let list = community(&app, &at(viewport));
        assert!(
            list.rows.len() <= bound,
            "{} rows at {offset_y}",
            list.rows.len()
        );
        assert_eq!(list.headers.len(), 2);
        // The rows near the viewport, and nothing else.
        assert_eq!(list.built(), list.metrics(false).built(viewport));
    }
    // A list of 100,000 rows (the most a list is laid out with): as many rows.
    let app = list_app(&[("online", 99_999)], &[(0, 99)], &[]);
    for offset_y in [0.0, 2_000_000.0, 1.0e9] {
        let viewport = MemberViewport {
            offset_y,
            height: 1_000.0,
        };
        let list = community(&app, &at(viewport));
        assert_eq!(list.metrics(false).total_rows(), 100_000);
        assert!(list.rows.len() <= bound, "{} rows", list.rows.len());
    }
}

/// The member numbers of the rows drawn by `list`'s view at `state`, as their names show.
fn drawn_members(app: &App, list: &MemberListModel, state: &member_list::State) -> Vec<u64> {
    let local = Local::default();
    let mut harness = Harness::sized(Size::new(LIST.width, 1.0e7));
    let mut frame = harness.frame(windowed::view(
        app,
        list,
        &local.media,
        &local.fonts,
        state,
        Some(GUILD),
        Some(GENERAL),
    ));
    let mut members: Vec<u64> = harness
        .placed(&mut frame)
        .into_iter()
        .filter_map(|(text, _)| text.strip_prefix("Member ")?.parse().ok())
        .collect();
    members.sort_unstable();
    members
}

#[test]
fn the_view_draws_only_the_render_window() {
    let app = list_app(&SIX_THOUSAND, &[(0, 99), (2_400, 2_599)], &[]);
    let probe = community(&app, &member_list::State::default());
    for (row, height) in [(2_500, 800.0), (2_450, 300.0), (2_560, 1_200.0)] {
        let viewport = viewport_at(&probe, row, height);
        let state = at(viewport);
        let list = community(&app, &state);
        let metrics = list.metrics(false);
        let render = metrics.render(viewport);
        let drawn = windowed::drawn_rows(&list, &metrics, viewport);
        // The render window, cut to the rows built (which hold it whole).
        assert_eq!(drawn, render, "{row} at {height}");
        assert!(list.built().start <= drawn.start && drawn.end <= list.built().end);
        // The widget tree holds the members of those rows and no other.
        let expected: Vec<u64> = list
            .members()
            .filter(|(at, _)| drawn.contains(at))
            .map(|(_, member)| number(member))
            .collect();
        assert!(!expected.is_empty());
        assert_eq!(drawn_members(&app, &list, &state), expected, "{row}");
        // At most the viewport and 512 px either side, and a chunk's rounding each way.
        let span = (height + 4.0 * 256.0) / 44.0;
        assert!(
            (drawn.end - drawn.start) as f32 <= span.ceil() + 2.0,
            "{drawn:?}"
        );
    }
}

#[test]
fn content_height_does_not_depend_on_what_is_loaded() {
    let held: [&[(u64, u64)]; 3] = [&[(0, 99)], &[(0, 99), (1_000, 1_099), (3_000, 3_199)], &[]];
    let models: Vec<MemberListModel> = held
        .iter()
        .map(|held| community(&list_app(&SIX_THOUSAND, held, &[]), &Default::default()))
        .collect();
    let metrics: Vec<_> = models.iter().map(|list| list.metrics(false)).collect();
    let height = metrics[0].content_height();
    assert_eq!(height, 32.0 * 2.0 + 44.0 * 5_998.0 + 8.0);
    for m in &metrics {
        assert_eq!(m.content_height(), height);
        assert_eq!(m.total_rows(), 6_000);
    }
    for row in 0..=6_000 {
        let top = metrics[0].row_top(row);
        assert!(metrics.iter().all(|m| m.row_top(row) == top), "row {row}");
    }
}

#[test]
fn rows_not_held_are_placeholders_and_headers_never_are() {
    // Rows 0–99 held; the "Offline" header at row 2,999 is not.
    let app = list_app(&SIX_THOUSAND, &[(0, 99)], &[]);
    let probe = community(&app, &Default::default());
    let list = community(&app, &at(viewport_at(&probe, 2_990, 800.0)));
    assert!(list.built().contains(&2_999));
    for (row, model) in (list.first..).zip(&list.rows) {
        match (row, model) {
            (2_999, RowModel::Header(1)) => {}
            (2_999, other) => panic!("row 2,999 is {other:?}"),
            (_, RowModel::Placeholder) => {}
            (_, other) => panic!("row {row} is {other:?}"),
        }
    }
    // At the top: the header and the held rows are rows, the first row not held a
    // placeholder.
    let top = community(&app, &at(viewport_at(&probe, 0, 3_000.0)));
    assert_eq!(top.row(0), Some(&RowModel::Header(0)));
    assert!(matches!(top.row(99), Some(RowModel::Member(_))));
    assert_eq!(top.row(100), Some(&RowModel::Placeholder));
    // Before any update, the list built from the members the client has: nothing missing.
    let fresh = common::cosmetics::cosmetics_app(&[]);
    let list = community(&fresh, &Default::default());
    assert!(!list.rows.is_empty());
    assert!(
        list.rows
            .iter()
            .all(|row| !matches!(row, RowModel::Placeholder))
    );
}

#[test]
fn a_placeholder_is_not_a_target() {
    // Rows 0–9 held: rows 10 and on, at the top of the window, are placeholders.
    let app = list_app(&SIX_THOUSAND, &[(0, 9)], &[]);
    let state = member_list::State::default();
    let list = community(&app, &state);
    assert_eq!(list.row(12), Some(&RowModel::Placeholder));
    let local = Local::default();
    let view = || {
        windowed::view(
            &app,
            &list,
            &local.media,
            &local.fonts,
            &state,
            Some(GUILD),
            Some(GENERAL),
        )
    };
    let metrics = list.metrics(false);
    let middle = |row: u64| Point::new(100.0, metrics.row_top(row) + 22.0);
    let mut harness = Harness::sized(LIST);
    // A held row is a target: the pointer over it hovers it, a click opens the profile.
    let mut frame = harness.frame(view());
    let moved = harness.event(
        &mut frame,
        middle(5),
        &iced::Event::Mouse(mouse::Event::CursorMoved {
            position: middle(5),
        }),
    );
    assert!(
        moved
            .iter()
            .any(|message| matches!(message, main::Message::Hover(_))),
        "{moved:?}"
    );
    let mut frame = harness.frame(view());
    let clicked = harness.click(&mut frame, middle(5), mouse::Button::Left);
    assert!(
        clicked
            .iter()
            .any(|message| matches!(message, main::Message::OpenProfile { .. })),
        "{clicked:?}"
    );
    // A placeholder: no hover, no click, no menu.
    let mut frame = harness.frame(view());
    let mut published = harness.event(
        &mut frame,
        middle(12),
        &iced::Event::Mouse(mouse::Event::CursorMoved {
            position: middle(12),
        }),
    );
    published.extend(harness.click(&mut frame, middle(12), mouse::Button::Left));
    published.extend(harness.click(&mut frame, middle(12), mouse::Button::Right));
    assert!(published.is_empty(), "{published:?}");
}

/// Moderators (2), Online (3, the second playing "Example Quest"), Offline (2): Task 6's
/// kind of list, with an Activity section.
fn small_groups(game: bool) -> Vec<MemberGroupModel> {
    let row = |i: u64, status: UserStatus, playing: bool| MemberModel {
        user_id: Snowflake(FIRST + i),
        name: format!("Member {i:05}"),
        status,
        owner: i == 0,
        role_color: None,
        bot: false,
        avatar: Avatar::Default(0),
        custom_status: (i == 3).then(|| flaxative_core::presence::CustomStatusView {
            text: Some("heads down".to_owned()),
            emoji: None,
            expires_at: None,
        }),
        game: playing.then(|| member_list::GameBlock {
            name: "Example Quest".to_owned(),
            clock: None,
            since: None,
            icon: None,
            key: flaxative_core::games::groups::PlayKey::of("Example Quest", None),
        }),
        cosmetics: None,
    };
    let group = |label: &str, members: Vec<MemberModel>| MemberGroupModel {
        label: label.to_owned(),
        count: members.len() as u64,
        members,
        icon: None,
    };
    vec![
        group(
            "Moderators",
            vec![
                row(0, UserStatus::Online, false),
                row(1, UserStatus::Idle, false),
            ],
        ),
        group(
            "Online",
            vec![
                row(2, UserStatus::Online, false),
                row(3, UserStatus::Online, game),
                row(4, UserStatus::Dnd, false),
            ],
        ),
        group(
            "Offline",
            vec![
                row(5, UserStatus::Offline, false),
                row(6, UserStatus::Offline, false),
            ],
        ),
    ]
}

#[test]
fn a_list_that_fits_is_drawn_as_the_column_was() {
    let app = common::app_with_history(Vec::new());
    let local = Local::default();
    for game in [false, true] {
        let groups = small_groups(game);
        let draw = |windowed: bool| {
            let element = if windowed {
                member_list::view_groups(
                    &app,
                    &groups,
                    ListKind::Community,
                    &local.media,
                    &local.fonts,
                    &local.member_list,
                    Some(GUILD),
                    Some(GENERAL),
                )
            } else {
                member_list::column_view(
                    &app,
                    &groups,
                    ListKind::Community,
                    &local.media,
                    &local.fonts,
                    &local.member_list,
                    Some(GUILD),
                    Some(GENERAL),
                )
            };
            let mut harness = Harness::sized(LIST);
            let mut frame = harness.frame(element);
            let placed: Vec<(String, Rectangle)> = harness.placed(&mut frame);
            let pixels = harness.draw(&frame, Point::new(-10.0, -10.0), "windowed_fits");
            (placed, pixels)
        };
        let (column, column_pixels) = draw(false);
        let (virtual_list, virtual_pixels) = draw(true);
        assert!(!column.is_empty());
        assert_eq!(virtual_list, column, "game: {game}");
        assert!(
            virtual_pixels == column_pixels,
            "the pixels differ (game: {game})"
        );
    }
}

#[test]
fn the_activity_section_ignores_rows_past_99() {
    // A player at row 40 and one at row 400, both held.
    let app = list_app(&SIX_THOUSAND, &[(0, 99), (350, 449)], &[40, 400]);
    let list = community(&app, &Default::default());
    let players: Vec<u64> = list.players.iter().map(number).collect();
    assert_eq!(players, [39]);
    // Row 400 still shows its game on its own row.
    let probe = viewport_at(&list, 400, 800.0);
    let scrolled = community(&app, &at(probe));
    let (_, row) = scrolled
        .members()
        .find(|(row, _)| *row == 400)
        .expect("row 400 built");
    assert!(row.game.is_some());
}

#[test]
fn the_activity_section_does_not_change_on_scroll() {
    let app = list_app(
        &SIX_THOUSAND,
        &[(0, 99), (2_400, 2_599)],
        &[3, 10, 60, 2_450],
    );
    let top = community(&app, &Default::default());
    assert_eq!(top.players.len(), 3);
    for row in [1_000, 2_500, 5_999] {
        let viewport = viewport_at(&top, row, 800.0);
        let list = community(&app, &at(viewport));
        assert_eq!(list.players, top.players, "at row {row}");
        assert_eq!(
            list.metrics(false).row_top(row),
            top.metrics(false).row_top(row)
        );
    }
}

/// The member numbers of the avatars and the banners the screen asks for at `state`.
fn images_asked(app: &App, state: &member_list::State) -> (Vec<u64>, Vec<u64>) {
    let local = Local {
        member_list: state.clone(),
        ..Local::default()
    };
    let model = main::model_with(app, &local.member_list);
    let (still, _) = media::wanted(&model, app, &local);
    let mut avatars: Vec<u64> = still
        .iter()
        .filter_map(|url| {
            let path = url.path().strip_prefix("/media/avatars/")?;
            let user: u64 = path.split('/').next()?.parse().ok()?;
            user.checked_sub(FIRST)
        })
        .collect();
    avatars.sort_unstable();
    avatars.dedup();
    let mut banners: Vec<u64> = media::banners_wanted(&model, app, &local)
        .iter()
        .filter_map(|url| {
            let file = url.path_segments()?.next_back()?;
            u64::from_str_radix(file.split('.').next()?, 16).ok()
        })
        .collect();
    banners.sort_unstable();
    (avatars, banners)
}

#[test]
fn images_are_asked_for_the_rows_near_the_viewport_only() {
    // Rows 0–99 and 2,000–2,059 held; the viewport on rows 2,050 to about 2,068.
    let app = list_app(&SIX_THOUSAND, &[(0, 99), (2_000, 2_059)], &[]);
    let probe = community(&app, &Default::default());
    let viewport = viewport_at(&probe, 2_050, 800.0);
    let state = at(viewport);
    let list = community(&app, &state);
    let near: Range<u64> = list.metrics(false).near(viewport);
    let held_near: Vec<u64> = list
        .members()
        .filter(|(row, _)| near.contains(row))
        .map(|(_, member)| number(member))
        .collect();
    // The rows near the viewport reach past the held ones: those are placeholders.
    assert!(near.end > 2_060, "{near:?}");
    let (avatars, banners) = images_asked(&app, &state);
    assert!(!avatars.is_empty());
    assert!(
        avatars.iter().all(|k| held_near.contains(k)),
        "{avatars:?} not within {held_near:?}"
    );
    assert_eq!(avatars, held_near, "every held row near the viewport");
    // The banners: of those rows only, at most the cap.
    assert!(!banners.is_empty());
    assert!(banners.len() <= media::MAX_STILL_BANNERS);
    assert!(
        banners.iter().all(|k| held_near.contains(k)),
        "{banners:?} not within {held_near:?}"
    );
    // At the top, none of those.
    let (top, _) = images_asked(&app, &member_list::State::default());
    assert!(top.iter().all(|k| *k < 100), "{top:?}");
}

#[test]
fn hover_and_clicks_reach_the_right_member_after_scrolling() {
    let app = list_app(&SIX_THOUSAND, &[(0, 99), (2_450, 2_549)], &[]);
    let probe = community(&app, &Default::default());
    let local = Local::default();
    let metrics = probe.metrics(false);
    // Scrolled so that row 2,500 is 100 px under the list's top.
    let offset = metrics.row_top(2_500) - 100.0;
    let mut harness = Harness::sized(LIST);
    let view = |state: &member_list::State, list: &MemberListModel| {
        windowed::view(
            &app,
            list,
            &local.media,
            &local.fonts,
            state,
            Some(GUILD),
            Some(GENERAL),
        )
    };
    let state = member_list::State::default();
    let list = community(&app, &state);
    let mut frame = harness.frame(view(&state, &list));
    let inside = Point::new(100.0, 400.0);
    let published = harness.event(
        &mut frame,
        inside,
        &iced::Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -offset },
        }),
    );
    let viewport = published
        .iter()
        .find_map(|message| match message {
            main::Message::MemberListScrolled(viewport) => Some(*viewport),
            _ => None,
        })
        .expect("the list reports where it is");
    assert_eq!(viewport.offset_y, offset);
    // The next frame: the rows of the new window, the scrollable where it was.
    let state = at(viewport);
    let list = community(&app, &state);
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(&state, &list), tree);
    let at_row = Point::new(100.0, 100.0 + 22.0);
    let target = list
        .members()
        .find(|(row, _)| *row == 2_500)
        .map(|(_, member)| member.user_id)
        .expect("row 2,500 built");
    let moved = harness.event(
        &mut frame,
        at_row,
        &iced::Event::Mouse(mouse::Event::CursorMoved { position: at_row }),
    );
    assert!(
        moved.iter().any(|message| matches!(
            message,
            main::Message::Hover(media::Hovered::MemberRow(user)) if *user == target
        )),
        "{moved:?}"
    );
    let clicked = harness.click(&mut frame, at_row, mouse::Button::Left);
    assert!(
        clicked.iter().any(|message| matches!(
            message,
            main::Message::OpenProfile { user_id, .. } if *user_id == target
        )),
        "{clicked:?}"
    );
}

#[test]
fn an_offset_past_a_shorter_list_counts_from_its_last_screen() {
    // Scrolled far down a long list, then a list of 300 rows: its last screen.
    let app = list_app(&[("online", 299)], &[(0, 299)], &[]);
    let viewport = MemberViewport {
        offset_y: 1.0e6,
        height: 800.0,
    };
    let list = community(&app, &at(viewport));
    let metrics = list.metrics(false);
    let last = metrics.content_height() - 800.0;
    let (first, end) = metrics.visible(viewport);
    assert_eq!(
        (first, end),
        metrics.visible(MemberViewport {
            offset_y: last,
            height: 800.0,
        })
    );
    assert_eq!(end, 299);
    assert_eq!(list.built().end, 300);
    let drawn = windowed::drawn_rows(&list, &metrics, viewport);
    assert_eq!(drawn.end, 300);
    assert!(drawn.start > 0, "{drawn:?}");
}

#[test]
fn a_group_dm_list_is_unchanged() {
    let app = common::app_with_history(Vec::new());
    let local = Local::default();
    let groups = small_groups(true);
    let members = Members::GroupDm(groups.clone());
    assert_eq!(members.kind(), ListKind::GroupDm);
    assert_eq!(members.groups(), groups);
    let placed = |element| {
        let mut harness = Harness::sized(LIST);
        let mut frame = harness.frame(element);
        harness.placed(&mut frame)
    };
    let dispatched = placed(member_list::view(
        &app,
        &members,
        &local.media,
        &local.fonts,
        &local.member_list,
        None,
        None,
    ));
    let column = placed(member_list::column_view(
        &app,
        &groups,
        ListKind::GroupDm,
        &local.media,
        &local.fonts,
        &local.member_list,
        None,
        None,
    ));
    assert_eq!(dispatched, column);
    // Today's column: rows of their own height 2 px apart, the game's line under the status.
    assert_eq!(
        member_list::row_height(&groups[1].members[1], ListKind::GroupDm),
        56.0
    );
}

#[test]
fn a_list_without_groups_is_its_member_rows() {
    // The pixels: member rows alone, 44 px apart, no header.
    let counts = [150];
    let metrics = member_list::layout::Metrics {
        top: 0.0,
        bottom: 8.0,
        counts: &counts,
        grouped: false,
    };
    assert_eq!(metrics.total_rows(), 150);
    assert!(!(0..150).any(|row| metrics.is_header(row)));
    assert_eq!(metrics.row_top(10), 440.0);
    assert_eq!(metrics.row_at(441.0), 10);
    assert_eq!(metrics.row_at(1.0e9), 149);
    assert_eq!(metrics.content_height(), 150.0 * 44.0 + 8.0);
    // A server list without groups is not shown (`MemberLists::get`): the list built from the
    // members the client has takes its place, every row held.
    let mut app = common::cosmetics::cosmetics_app(&[]);
    let items: Vec<Value> = (1..=100)
        .map(|row| item(&[("online", 150)], row, &[]))
        .collect();
    let frame = json!({
        "op": 0,
        "t": "GUILD_MEMBER_LIST_UPDATE",
        "d": {
            "guild_id": GUILD.0.to_string(),
            "id": GENERAL.0.to_string(),
            "channel_id": GENERAL.0.to_string(),
            "member_count": 150,
            "online_count": 150,
            "groups": [],
            "ops": [{"op": "SYNC", "range": [0, 99], "items": items}],
        },
    });
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    let list = community(&app, &Default::default());
    assert!(list.grouped);
    assert!(!list.rows.is_empty());
    assert!(
        list.rows
            .iter()
            .all(|row| !matches!(row, RowModel::Placeholder))
    );
}
