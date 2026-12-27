//! A community's member list in slots (member list ranges spec §5.1, §5.2, §7.2; plan Task 6):
//! the pixel layout ([`layout::Metrics`]) against a brute-force walk, the buffer and the render
//! window against the original's arithmetic, the drawn list's rows 44 px apart and headers
//! 32 px, a group DM's column unchanged, and the one line under the name.

use flaxative_core::{App, Avatar};
use flaxative_ui::Local;
use flaxative_ui::screens::main::member_list::layout::{self, HEADER_SLOT, Metrics, SLOT};
use flaxative_ui::screens::main::member_list::{self, GameBlock, ListKind, MemberViewport};
use flaxative_ui::screens::main::{self, MemberGroupModel, MemberModel};
use fluxer_proto::{Snowflake, UserStatus};
use iced::{Point, Rectangle, mouse};

mod common;
mod headless;
use headless::Harness;

const WINDOW: iced::Size = iced::Size::new(1280.0, 800.0);

/// The pixel rows of `counts` walked one by one: each row's top (and the end after the
/// last), and whether it is a header. A group with a count of 0 takes no row.
fn walk(top: f32, counts: &[u64]) -> (Vec<f32>, Vec<bool>) {
    let mut tops = Vec::new();
    let mut headers = Vec::new();
    let mut y = top;
    for &count in counts.iter().filter(|count| **count > 0) {
        tops.push(y);
        headers.push(true);
        y += HEADER_SLOT;
        for _ in 0..count {
            tops.push(y);
            headers.push(false);
            y += SLOT;
        }
    }
    tops.push(y);
    (tops, headers)
}

fn metrics(top: f32, counts: &[u64]) -> Metrics<'_> {
    Metrics::grouped(top, 8.0, counts)
}

#[test]
fn pixels_match_a_walk() {
    let forty: Vec<u64> = (0..40).map(|i| [0, 1, 7, 30][i % 4]).collect();
    let cases: [(f32, Vec<u64>); 7] = [
        (0.0, vec![]),
        (0.0, vec![0, 0]),
        (0.0, vec![1]),
        (92.0, vec![12]),
        (0.0, vec![3, 0, 20, 5]),
        (264.0, forty),
        (0.0, vec![40_000, 59_999]),
    ];
    for (top, counts) in &cases {
        let m = metrics(*top, counts);
        let (tops, headers) = walk(*top, counts);
        let total = headers.len() as u64;
        let what = format!("top {top}, {} groups", counts.len());
        assert_eq!(m.total_rows(), total, "{what}");
        assert_eq!(m.content_height(), tops[headers.len()] + 8.0, "{what}");
        for (row, (&y, &header)) in tops.iter().zip(&headers).enumerate() {
            let row = row as u64;
            assert_eq!(m.row_top(row), y, "{what}: row {row}");
            assert_eq!(m.is_header(row), header, "{what}: row {row}");
            let height = if header { HEADER_SLOT } else { SLOT };
            assert_eq!(m.row_height(row), height, "{what}: row {row}");
            assert_eq!(m.row_at(y), row, "{what}: row {row}'s top");
            assert_eq!(m.row_at(y + 0.5), row, "{what}: row {row}");
            assert_eq!(m.row_at(y + height - 0.5), row, "{what}: row {row}'s end");
        }
        assert_eq!(m.row_top(total), tops[headers.len()], "{what}: the end");
        // Above the rows: row 0; below them: the last row (0 without rows).
        let last = total.saturating_sub(1);
        assert_eq!(m.row_at(top - 1.0), 0, "{what}");
        assert_eq!(m.row_at(f32::NEG_INFINITY), 0, "{what}");
        assert_eq!(m.row_at(f32::NAN), 0, "{what}");
        assert_eq!(m.row_at(tops[headers.len()]), last, "{what}");
        assert_eq!(m.row_at(f32::INFINITY), last, "{what}");
    }
    // Rows 0 to 100,000: the last under two headers and 99,998 members, exact in f32.
    let counts = [40_000, 59_999];
    let m = metrics(0.0, &counts);
    assert_eq!(m.total_rows(), 100_001);
    assert_eq!(m.row_top(100_000), 2.0 * HEADER_SLOT + 99_998.0 * SLOT);
}

#[test]
fn rows_stop_at_100_001() {
    for counts in [
        vec![u64::MAX],
        vec![u64::MAX, u64::MAX],
        vec![60_000, 60_000],
    ] {
        let m = metrics(0.0, &counts);
        assert_eq!(m.total_rows(), layout::MAX_ROWS, "{counts:?}");
        let end = m.row_top(layout::MAX_ROWS);
        assert_eq!(m.row_top(u64::MAX), end, "{counts:?}");
        assert_eq!(m.row_at(end + 1_000.0), layout::MAX_ROWS - 1, "{counts:?}");
        assert!(m.content_height().is_finite());
    }
}

#[test]
fn the_buffer_is_half_a_viewport() {
    let buffer = |height: f32| {
        Metrics::buffer_rows(MemberViewport {
            offset_y: 0.0,
            height,
        })
    };
    assert_eq!(buffer(0.0), 1);
    assert_eq!(buffer(44.0), 1);
    assert_eq!(buffer(1_000.0), 12);
    assert_eq!(buffer(2_160.0), 25);
    assert_eq!(buffer(f32::NAN), 1);
    assert_eq!(buffer(f32::INFINITY), 1);
    assert_eq!(buffer(-50.0), 1);
}

#[test]
fn the_render_window_is_the_originals() {
    // One group of 1,000 members: its header 0..32, member n at 32 + 44 n.
    let counts = [1_000];
    let m = metrics(0.0, &counts);
    let at = |offset_y: f32, height: f32| MemberViewport { offset_y, height };
    // `quantizeMemberListScrollSpan(0, 600, 256)`: 0..1,024 px, the rows at both ends.
    assert_eq!(
        m.render(at(0.0, 600.0)),
        m.row_at(0.0)..m.row_at(1_024.0) + 1
    );
    assert_eq!(m.render(at(0.0, 600.0)), 0..24);
    // `quantizeMemberListScrollSpan(1000, 600, 256)`: 512..2,048 px.
    assert_eq!(
        m.render(at(1_000.0, 600.0)),
        m.row_at(512.0)..m.row_at(2_048.0) + 1
    );
    assert_eq!(m.render(at(1_000.0, 600.0)), 11..47);
    // The visible rows, and the rows within a screen either side.
    assert_eq!(m.visible(at(1_000.0, 600.0)), (23, 36));
    assert_eq!(
        m.near(at(1_000.0, 600.0)),
        m.row_at(400.0)..m.row_at(2_200.0) + 1
    );
    // An offset past the end counts from the last screen; an empty list draws nothing.
    let last = m.content_height() - 600.0;
    assert_eq!(m.render(at(1.0e9, 600.0)), m.render(at(last, 600.0)));
    assert_eq!(m.render(at(1.0e9, 600.0)).end, 1_001);
    assert_eq!(metrics(0.0, &[]).render(at(0.0, 600.0)), 0..0);
    assert_eq!(metrics(0.0, &[]).visible(at(0.0, 600.0)), (0, 0));
    // A viewport inside what precedes the rows (the Activity section): row 0 for both.
    assert_eq!(metrics(900.0, &counts).visible(at(0.0, 600.0)), (0, 0));
}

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
            text: Some("heads down".to_owned()),
            emoji: None,
            expires_at: None,
        }),
        game,
        cosmetics: None,
    }
}

fn playing() -> Option<GameBlock> {
    Some(GameBlock {
        name: "Example Quest".to_owned(),
        clock: None,
        since: None,
        icon: None,
        key: flaxative_core::games::groups::PlayKey::of("Example Quest", None),
    })
}

fn group(label: &str, members: Vec<MemberModel>) -> MemberGroupModel {
    MemberGroupModel {
        label: label.to_owned(),
        count: members.len() as u64,
        members,
        icon: None,
    }
}

/// Moderators (2), Online (3), Offline (2): plain rows, ids from 100.
fn plain_groups() -> Vec<MemberGroupModel> {
    let mut next = 100;
    let mut rows = |count: u64| -> Vec<MemberModel> {
        let rows = (next..next + count)
            .map(|user| member(user, false, None))
            .collect();
        next += count;
        rows
    };
    vec![
        group("Moderators", rows(2)),
        group("Online", rows(3)),
        group("Offline", rows(2)),
    ]
}

fn app() -> App {
    common::app_with_history(Vec::new())
}

/// The texts of `groups`' list of `kind`, drawn alone.
fn placed(app: &App, groups: &[MemberGroupModel], kind: ListKind) -> Vec<(String, Rectangle)> {
    let local = Local::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(member_list::view_groups(
        app,
        groups,
        kind,
        &local.media,
        &local.fonts,
        &local.member_list,
        None,
        None,
    ));
    harness.placed(&mut frame)
}

/// The top of the last text that starts with `prefix` (a row's, after the Activity card's).
fn y_of_last(placed: &[(String, Rectangle)], prefix: &str) -> f32 {
    placed
        .iter()
        .rev()
        .find(|(text, _)| text.starts_with(prefix))
        .unwrap_or_else(|| panic!("no {prefix:?} in {placed:?}"))
        .1
        .y
}

fn y_of(placed: &[(String, Rectangle)], prefix: &str) -> f32 {
    placed
        .iter()
        .find(|(text, _)| text.starts_with(prefix))
        .unwrap_or_else(|| panic!("no {prefix:?} in {placed:?}"))
        .1
        .y
}

#[test]
fn a_community_row_is_44_px_apart_and_a_header_32() {
    let app = app();
    let groups = plain_groups();
    let placed = placed(&app, &groups, ListKind::Community);
    let counts: Vec<u64> = groups.iter().map(|group| group.count).collect();
    let m = metrics(0.0, &counts);
    // Each header's label 12 px under its slot's top (its padding); each plain row's name
    // 12 px under its slot's top (the 40 px row centred in 44, its 4 px padding, the 20 px
    // name centred beside the 32 px avatar). Measured from the first header.
    let origin = y_of(&placed, "Moderators — 2");
    let mut row = 0;
    for group in &groups {
        let label = format!("{} — {}", group.label, group.count);
        assert_eq!(
            y_of(&placed, &label) - origin,
            m.row_top(row) - m.row_top(0),
            "{label}"
        );
        assert_eq!(m.row_height(row), 32.0);
        row += 1;
        for member in &group.members {
            assert_eq!(
                y_of(&placed, &member.name) - origin,
                m.row_top(row) - m.row_top(0),
                "{}",
                member.name
            );
            assert_eq!(m.row_height(row), 44.0);
            row += 1;
        }
    }
    // The list's height and the rows near a viewport agree with the slots.
    assert_eq!(
        member_list::list_height(&groups, ListKind::Community, false),
        m.content_height()
    );
}

#[test]
fn a_group_dm_list_is_unchanged() {
    // Today's column: a 32 px header, rows of their own height, 2 px between everything.
    let app = app();
    let groups = vec![group(
        "Online",
        vec![
            member(1, false, None),
            member(2, true, playing()),
            member(3, false, None),
        ],
    )];
    // The Activity section (its header and one card: 92) and 2 px, then
    // 32 + 2 + 40 + 2 + 56 + 2 + 40 + 8.
    assert_eq!(
        member_list::list_height(&groups, ListKind::GroupDm, false),
        94.0 + 182.0
    );
    assert_eq!(
        member_list::row_height(&groups[0].members[1], ListKind::GroupDm),
        56.0
    );
    let placed = placed(&app, &groups, ListKind::GroupDm);
    // The header's label 12 px under its top; a 40 px row's name 10 px under the row's top.
    let origin = y_of(&placed, "Online — 3") - 12.0;
    assert_eq!(y_of(&placed, "member 1") - origin, 32.0 + 2.0 + 10.0);
    assert_eq!(
        y_of(&placed, "member 3") - origin,
        32.0 + 2.0 + 40.0 + 2.0 + 56.0 + 2.0 + 10.0
    );
    // The game's line under the status's.
    let status = y_of(&placed, "heads down");
    assert_eq!(y_of_last(&placed, "Example Quest"), status + 14.0);
    // The rows near a screen of 100 px at the top (-100 to 200 px): the first two, not the
    // third (its top at 94 + 134).
    let near = member_list::visible_rows(
        &groups,
        ListKind::GroupDm,
        MemberViewport {
            offset_y: 0.0,
            height: 100.0,
        },
        false,
    );
    assert_eq!(near, 0..2);
}

/// The texts of `member`'s row in a community list of its own, drawn alone.
fn one_row(app: &App, member: MemberModel) -> Vec<(String, Rectangle)> {
    placed(app, &[group("Online", vec![member])], ListKind::Community)
}

#[test]
fn one_line_under_the_name() {
    let app = app();
    let community = ListKind::Community;
    // A custom status alone: the status's line.
    let status = member(1, true, None);
    assert_eq!(member_list::row_height(&status, community), 42.0);
    let placed = one_row(&app, status);
    assert_eq!(
        y_of(&placed, "heads down"),
        y_of(&placed, "member 1") + 20.0
    );
    // A game alone: the game's line.
    let game = member(2, false, playing());
    assert_eq!(member_list::row_height(&game, community), 42.0);
    let placed = one_row(&app, game);
    assert_eq!(
        y_of_last(&placed, "Example Quest"),
        y_of_last(&placed, "member 2") + 20.0
    );
    // Both: the status's line, no game's line; the glyph at the row's end.
    let both = member(3, true, playing());
    assert_eq!(member_list::row_height(&both, community), 42.0);
    assert!(member_list::game_glyph_shown(&both, community));
    assert!(!member_list::game_line_shown(&both, community));
    let placed = one_row(&app, both.clone());
    assert_eq!(
        y_of(&placed, "heads down"),
        y_of_last(&placed, "member 3") + 20.0
    );
    // The game's name only on the Activity card above the groups.
    let games = placed
        .iter()
        .filter(|(text, _)| text.contains("Example Quest"))
        .count();
    assert_eq!(games, 1, "{placed:?}");
    // Neither: a 40 px row.
    assert_eq!(
        member_list::row_height(&member(4, false, None), community),
        40.0
    );
    // A community's row is never above 42 px.
    for custom in [false, true] {
        for game in [None, playing()] {
            assert!(member_list::row_height(&member(5, custom, game), community) <= 42.0);
        }
    }
    // The glyph's tooltip opens on the pointer (iced's tooltip overlay does not list its
    // text; its label is `status_popout::playing`, "Playing Example Quest").
    assert_eq!(
        main::status_popout::playing("Example Quest"),
        "Playing Example Quest"
    );
    let with_glyph = hover_glyph(&app, both);
    assert!(with_glyph, "the glyph's tooltip is open");
    let without = hover_glyph(&app, member(6, true, None));
    assert!(!without, "no glyph, no tooltip");
}

/// Whether a tooltip opens with the pointer where a community row's glyph is: 12 px wide at
/// the row's end (the list's 8 px padding, the row's 8 px), centred on the row.
fn hover_glyph(app: &App, member: MemberModel) -> bool {
    let local = Local::default();
    let groups = [group("Online", vec![member])];
    let view = || {
        member_list::view_groups(
            app,
            &groups,
            ListKind::Community,
            &local.media,
            &local.fonts,
            &local.member_list,
            None,
            None,
        )
    };
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(view());
    let name = y_of_last(&harness.placed(&mut frame), "member");
    // The name's line (20 px) and the status's (14 px), centred on the row.
    let at = Point::new(
        8.0 + member_list::ROW_WIDTH - 8.0 - 6.0,
        name + (20.0 + 14.0) / 2.0,
    );
    let _ = harness.event(
        &mut frame,
        at,
        &iced::Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(), tree);
    harness.overlay(&mut frame).is_some()
}

#[test]
fn images_are_still_asked_only_near_the_viewport() {
    // The rows whose images are asked for (`visible_rows`, a community's slots) are the
    // member rows of `Metrics::near`, whatever the viewport.
    let mut next = 0;
    let mut rows = |count: u64| -> Vec<MemberModel> {
        let rows = (next..next + count)
            .map(|user| member(user + 1, false, None))
            .collect();
        next += count;
        rows
    };
    let groups = vec![
        group("Moderators", rows(3)),
        group("Online", rows(500)),
        group("Offline", rows(200)),
    ];
    let counts: Vec<u64> = groups.iter().map(|group| group.count).collect();
    let m = metrics(0.0, &counts);
    // The member index of each row (`None` for a header).
    let (_, headers) = walk(0.0, &counts);
    let mut index = 0;
    let members: Vec<Option<usize>> = headers
        .iter()
        .map(|header| {
            (!header).then(|| {
                index += 1;
                index - 1
            })
        })
        .collect();
    for (offset_y, height) in [
        (0.0, 800.0),
        (0.0, 300.0),
        (5_000.5, 800.0),
        (21_000.5, 1_000.0),
        (1.0e7, 800.0),
    ] {
        let viewport = MemberViewport { offset_y, height };
        let range = member_list::visible_rows(&groups, ListKind::Community, viewport, false);
        let near: Vec<usize> = m
            .near(viewport)
            .filter_map(|row| members[usize::try_from(row).expect("a row")])
            .collect();
        assert_eq!(range.collect::<Vec<_>>(), near, "{viewport:?}");
    }
}
