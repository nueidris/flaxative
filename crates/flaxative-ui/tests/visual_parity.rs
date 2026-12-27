//! What a CSS theme and the original's rows look like together, measured in the pixels of the
//! whole client: the line pitch, the room at the end of the messages, the typing line, the
//! mention's fill, the badges and role colours, the hovered and selected rows, the rail.
//!
//! The themes and the people are invented. Every area measured has one flat colour, so what is
//! not that colour is ink. Drawn with the software renderer: no GPU is needed.

use std::path::Path;
use std::sync::Arc;

use flaxative_core::{App, CoreEvent, UserAction, theme_css};
use flaxative_ui::screens::main::composer::status_rail::HEIGHT;
use flaxative_ui::screens::main::media::Hovered;
use flaxative_ui::testing::Offscreen;
use flaxative_ui::theme::{Skin, Theme};
use flaxative_ui::widgets::{message_row, user_tag};
use flaxative_ui::{Local, view};
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use iced::advanced::mouse;
use iced::{Event, Point, Size};
use image::RgbaImage;
use serde_json::{Value, json};

mod common;
mod headless;

use common::{ADA, BOB, CHARLIE, DM_HEDY, GENERAL, GUILD, NEW};
use headless::Harness;

const SIZE: (u32, u32) = (1280, 720);
const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
/// The unavailable guild of the READY fixture.
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);

const PANEL: Rgb = [0x20, 0x30, 0x40];
const BOX: Rgb = [0x50, 0x30, 0x10];
const LIST: Rgb = [0x30, 0x30, 0x30];
const BADGE: Rgb = [0x10, 0xc0, 0x20];
/// The colour of the fixture's role "Moderators".
const ROLE: Rgb = [0xe6, 0x7e, 0x22];
const FLAT: &str = "
    :root { --background-textarea: transparent; --brand-primary: #10c020 }
    [class*='ChannelChatLayout.module__messagesArea_'] { background: #203040 }
    [data-flx='channel.channel-chat-layout.textarea-area'] { background: #503010 }
    [class*='MemberListContainer.module__memberListContainer_'],
    [class*='dmListContainer_'] { background: #303030 }
";

type Rgb = [u8; 3];

/// Keep it for as long as something is drawn with it: a [`Theme`] does not own its skin.
fn skin(css: &str) -> Arc<Skin> {
    let sheet = theme_css::Theme::parse(css).expect("a style sheet");
    let size = Size::new(1280.0, 720.0);
    Skin::new(&sheet, Theme::DARK, size, false).expect("a theme")
}

/// #general with `history`, read: no bar of new messages over the first of them.
fn chat(history: Vec<Message>) -> App {
    let mut app = common::app_with_history(history);
    common::user(&mut app, UserAction::MarkRead(GENERAL));
    app
}

fn local_for(app: &App) -> Local {
    let mut local = Local::default();
    local.login.sync(app);
    local.account.messages.sync(app);
    common::load_fixture_images(app, &mut local);
    local
}

/// The client in `skin`, also left in cargo's temporary directory for tests, to look at.
fn draw(name: &str, skin: &Skin, app: &App, local: &Local) -> RgbaImage {
    let image = Offscreen::tiny_skia()
        .with_theme(skin.theme())
        .render(view(app, local), SIZE);
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("parity-{name}.png"));
    image.save(&to).expect("the frame is written");
    image
}

fn at(image: &RgbaImage, x: u32, y: u32) -> Rgb {
    let [r, g, b, _] = image.get_pixel(x, y).0;
    [r, g, b]
}

fn close(a: Rgb, b: Rgb, tolerance: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

/// Left and top, then right and bottom after the last pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

/// The smallest area with every pixel that `wanted` picks.
fn bounds(image: &RgbaImage, wanted: impl Fn(u32, u32) -> bool) -> Option<Area> {
    image
        .enumerate_pixels()
        .filter(|&(x, y, _)| wanted(x, y))
        .fold(None, |area, (x, y, _)| {
            let area = area.unwrap_or(Area {
                left: x,
                top: y,
                right: 0,
                bottom: 0,
            });
            Some(Area {
                left: area.left.min(x),
                top: area.top.min(y),
                right: area.right.max(x + 1),
                bottom: area.bottom.max(y + 1),
            })
        })
}

fn extent(image: &RgbaImage, color: Rgb) -> Area {
    bounds(image, |x, y| close(at(image, x, y), color, 1))
        .unwrap_or_else(|| panic!("nothing has the colour {color:?}"))
}

fn difference(a: &RgbaImage, b: &RgbaImage) -> Option<Area> {
    bounds(a, |x, y| a.get_pixel(x, y) != b.get_pixel(x, y))
}

/// The rows of `area` with something that is not `ground`, as runs `[start, end)`.
fn ink(image: &RgbaImage, area: Area, ground: Rgb) -> Vec<[u32; 2]> {
    let mut runs: Vec<[u32; 2]> = Vec::new();
    for y in area.top..area.bottom {
        if (area.left..area.right).any(|x| !close(at(image, x, y), ground, 2)) {
            match runs.last_mut() {
                Some(run) if run[1] == y => run[1] = y + 1,
                _ => runs.push([y, y + 1]),
            }
        }
    }
    runs
}

/// Where the messages panel has text: after the avatars, before the scrollbar.
fn text_column(panel: Area) -> Area {
    Area {
        left: panel.left + pixels(message_row::CONTENT_INSET),
        right: panel.right - 24,
        ..panel
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a small whole length"
)]
fn pixels(length: f32) -> u32 {
    length as u32
}

/// A message of a user of the fixtures, `minutes` into the hour, with `more` in its JSON.
fn written(minutes: u32, author: u64, content: &str, more: Value) -> Message {
    let (username, global_name) = match author {
        CHARLIE => ("charlie", Some("Charlie")),
        ADA => ("ada", Some("Ada L.")),
        _ => ("relay", None),
    };
    let mut message = json!({
        "id": (NEW + u64::from(minutes)).to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {
            "id": author.to_string(), "username": username, "discriminator": "0000",
            "global_name": global_name, "bot": author == BOB,
        },
        "type": 0,
        "content": content,
        "timestamp": format!("2026-11-11T14:{minutes:02}:00Z"),
        "mentions": [], "attachments": [], "embeds": [],
    });
    let fields = message.as_object_mut().expect("an object");
    fields.extend(more.as_object().expect("an object").clone());
    serde_json::from_value(message).expect("a message")
}

fn conversation() -> Vec<Message> {
    let authors = [CHARLIE, ADA, BOB];
    (0u32..24)
        .zip(authors.into_iter().cycle())
        .map(|(n, author)| written(n, author, "HHHH HHHH", json!({})))
        .collect()
}

fn dispatch(app: &mut App, event: &str, data: Value) {
    let event = GatewayEvent::from_dispatch(event, data).expect("a typed dispatch");
    app.apply(CoreEvent::Gateway(event));
}

/// Charlie (Moderators), ada with `status` and the bot relay in the member list, all online.
fn with_members(mut app: App, status: &str) -> App {
    let mut frame: Value = serde_json::from_str(MEMBER_LIST).expect("the member list");
    let data = &mut frame["d"];
    data["groups"][1]["count"] = json!(2);
    data["groups"].as_array_mut().expect("groups").truncate(2);
    data["online_count"] = json!(3);
    let items = data["ops"][0]["items"].as_array_mut().expect("items");
    items[2]["group"]["count"] = json!(2);
    items[3]["member"]["presence"]["custom_status"] = json!({ "text": status });
    items.remove(4);
    items[4]["member"]["presence"]["status"] = json!("online");
    dispatch(&mut app, "GUILD_MEMBER_LIST_UPDATE", frame["d"].take());
    app
}

#[test]
fn message_lines_have_the_pitch_of_the_theme() {
    let long = written(1, ADA, &"HHHH ".repeat(150), json!({}));
    let app = chat(vec![long]);
    let local = local_for(&app);
    for (name, css, pitch) in [
        ("lines-default", String::new(), 22),
        (
            "lines-24",
            ":root { --message-line-height: 24px }".to_owned(),
            24,
        ),
    ] {
        let image = draw(name, &skin(&format!("{FLAT}{css}")), &app, &local);
        let lines = ink(&image, text_column(extent(&image, PANEL)), PANEL);
        let last = &lines[lines.len() - 5..];
        for pair in last.windows(2) {
            assert_eq!(pair[1][0] - pair[0][0], pitch, "{name}: {lines:?}");
        }
    }
}

#[test]
fn the_last_message_and_the_typing_line_have_room_of_their_own() {
    let quiet = chat(conversation());
    let mut typing = chat(conversation());
    typing.apply(CoreEvent::Gateway(common::dispatch(common::TYPING_START)));
    let [quiet_local, typing_local] = [&quiet, &typing].map(local_for);

    for gap in [0, 10, 30] {
        for padding in [0, 8] {
            let skin = skin(&format!(
                "{FLAT}
                [data-flx='channel.channel-chat-layout.container'] {{ row-gap: {gap}px }}
                [data-flx='channel.lexical-channel-textarea-content.\
                flx-channel-textarea-typing-slot'] {{ padding: {padding}px 0 }}"
            ));
            let name = format!("room-{gap}-{padding}");
            let before = draw(&name, &skin, &quiet, &quiet_local);
            let after = draw(&format!("{name}-typing"), &skin, &typing, &typing_local);

            let panel = extent(&before, PANEL);
            assert_eq!(extent(&before, BOX).top - panel.bottom, gap, "{name}");
            let last = ink(&before, text_column(panel), PANEL)
                .last()
                .expect("messages")[1];
            let line = difference(&before, &after).expect("the typing line shows");
            println!("{name}: {panel:?}, last ink {last}, typing {line:?}");
            let rail = pixels(HEIGHT) + 2 * padding;
            assert!(panel.bottom - last >= rail, "{name}: {last} {panel:?}");
            assert!(line.top >= last + padding, "{name}: {last} {line:?}");
            assert!(
                line.bottom + padding <= panel.bottom,
                "{name}: {line:?} {panel:?}"
            );
            assert!(
                line.left >= panel.left && line.right <= panel.right,
                "{name}: {line:?} {panel:?}"
            );
        }
    }
}

#[test]
fn the_bundled_preset_keeps_the_end_of_the_messages_free() {
    let preset = include_str!("../src/theme/crystal_glass.css");
    let skin = skin(&[preset, FLAT].concat());
    let quiet = chat(conversation());
    let mut typing = chat(conversation());
    typing.apply(CoreEvent::Gateway(common::dispatch(common::TYPING_START)));
    let before = draw("preset-room", &skin, &quiet, &local_for(&quiet));
    let after = draw("preset-room-typing", &skin, &typing, &local_for(&typing));

    let panel = extent(&before, PANEL);
    // Between the round corners: the messages' lines, and the panel's edge without its border.
    let text = Area {
        bottom: panel.bottom - 1,
        ..text_column(panel)
    };
    let last = ink(&before, text, PANEL).last().expect("messages")[1];
    let line = difference(&before, &after).expect("the typing line shows");
    println!("preset: {panel:?}, last ink {last}, typing {line:?}");
    assert!(panel.bottom - last >= pixels(HEIGHT), "{last} {panel:?}");
    assert!(line.top >= last && line.bottom < panel.bottom, "{line:?}");
    assert!(extent(&before, BOX).top >= panel.bottom + 10, "{panel:?}");

    // The page, and with it the wallpaper, shows between the panels as around them.
    let between = at(
        &before,
        u32::midpoint(panel.left, panel.right),
        panel.bottom + 5,
    );
    let around = at(&before, 2, 2);
    println!("preset: {between:?} between the panels, {around:?} around them");
    assert!(close(between, around, 1), "{between:?} {around:?}");
}

#[test]
fn a_mention_that_quotes_a_message_is_filled_evenly() {
    let asked = written(1, CHARLIE, "HHHH", json!({}));
    let reply = json!({
        "type": 19,
        "mentions": [asked.author],
        "message_reference": {
            "channel_id": GENERAL.to_string(), "message_id": asked.id.to_string(), "type": 0,
        },
        "referenced_message": asked,
    });
    let content = format!("<@{CHARLIE}> HHHH");
    for (name, more) in [
        ("mention", json!({ "mentions": [asked.author] })),
        ("mention-reply", reply),
    ] {
        let history = vec![
            asked.clone(),
            written(2, ADA, &content, more),
            written(3, BOB, "HHHH", json!({})),
        ];
        let app = chat(history);
        let skin = skin(&format!("{FLAT} :root {{ --message-line-height: 24px }}"));
        let image = draw(name, &skin, &app, &local_for(&app));

        let panel = extent(&image, PANEL);
        let edge = Area {
            left: panel.right - 25,
            right: panel.right - 24,
            ..panel
        };
        let fills = ink(&image, edge, PANEL);
        let [fill] = fills.as_slice() else {
            panic!("{name}: one filled row, not {fills:?}");
        };
        let gold = at(&image, edge.left, fill[0] + 1);
        let inside = Area {
            left: panel.left + 8,
            top: fill[0],
            right: edge.left,
            bottom: fill[1],
        };
        let lines = ink(&image, inside, gold);
        let above = lines[0][0] - fill[0];
        let below = fill[1] - lines[lines.len() - 1][1];
        println!("{name}: {fill:?} {gold:?}, {above} above, {below} below");
        if name == "mention-reply" {
            // Owner comparison requires visible breathing room inside the quoted mention,
            // especially below the text; do not pass by removing the upper margin.
            assert!((5..=13).contains(&above), "{name}: {above} px above");
            assert!((8..=16).contains(&below), "{name}: {below} px below");
            assert!(above.abs_diff(below) <= 6, "{name}: {above} and {below}");
        } else {
            assert!((2..=10).contains(&above), "{name}: {above} px above");
            assert!((2..=10).contains(&below), "{name}: {below} px below");
            assert!(above.abs_diff(below) <= 5, "{name}: {above} and {below}");
        }

        let around = ink(&image, text_column(panel), PANEL);
        let row = around
            .iter()
            .position(|run| run[0] <= fill[0] && fill[1] <= run[1])
            .expect("the filled row");
        assert_eq!(around[row], *fill, "{name}: other rows touch the fill");
        assert!(fill[0] - around[row - 1][1] >= 16, "{name}: {around:?}");
        assert!(around[row + 1][0] - fill[1] >= 16, "{name}: {around:?}");
    }
}

#[test]
fn bots_have_their_badge_and_moderators_the_colour_of_their_role() {
    let app = with_members(chat(conversation()), "Reading");
    let image = draw("names", &skin(FLAT), &app, &local_for(&app));
    let badge_height = pixels(user_tag::HEIGHT);

    // The bot wrote three of the visible messages and is one of the members.
    for (name, ground, bots) in [("messages", PANEL, 3), ("members", LIST, 1)] {
        let area = extent(&image, ground);
        let has = |x: u32, y: u32| {
            (area.left..area.right).contains(&x) && (area.top..area.bottom).contains(&y)
        };
        let badge = bounds(&image, |x, y| {
            has(x, y) && close(at(&image, x, y), BADGE, 2)
        })
        .unwrap_or_else(|| panic!("no BOT badge in the {name}"));
        println!("{name}: {badge:?}");
        // The whole height of each badge in one of its columns, with any blurred edge. The same
        // column crosses the names and times of the rows without a badge.
        let column = Area {
            left: badge.left + 3,
            right: badge.left + 4,
            top: badge.top - 2,
            bottom: badge.bottom + 2,
        };
        let mut runs = ink(&image, column, ground);
        runs.retain(|run| (run[0]..run[1]).any(|y| close(at(&image, column.left, y), BADGE, 2)));
        println!("{name}: badges {runs:?}");
        assert_eq!(runs.len(), bots, "{name}: {runs:?}");
        assert!(
            runs.iter().all(|run| run[1] - run[0] == badge_height),
            "{name}: {runs:?}"
        );
        let colored = image
            .enumerate_pixels()
            .filter(|&(x, y, _)| has(x, y) && close(at(&image, x, y), ROLE, 24))
            .count();
        assert!(colored > 10, "{name}: {colored} pixels of the role colour");
    }
}

/// Asserts that `hovered` is `idle` with one rounded, neutral, lighter row on [`LIST`], and
/// returns that row and its colour.
fn hovered_row(name: &str, idle: &RgbaImage, hovered: &RgbaImage) -> (Area, Rgb) {
    let row = difference(idle, hovered).unwrap_or_else(|| panic!("{name}: no hover"));
    let fill = at(hovered, row.left + 2, u32::midpoint(row.top, row.bottom));
    println!("{name}: {row:?} {fill:?}");
    assert!(fill[0] > LIST[0], "{name}: {fill:?}");
    assert!(
        fill.iter().all(|c| c.abs_diff(fill[0]) <= 1),
        "{name}: {fill:?} has a tint"
    );
    for (x, y) in [
        (row.left, row.top),
        (row.right - 1, row.top),
        (row.left, row.bottom - 1),
        (row.right - 1, row.bottom - 1),
    ] {
        assert!(close(at(hovered, x, y), LIST, 2), "{name}: a square corner");
    }
    (row, fill)
}

#[test]
fn a_hovered_member_has_a_rounded_neutral_row() {
    let app = with_members(chat(conversation()), "Reading");
    let mut local = local_for(&app);
    let skin = skin(FLAT);
    let idle = draw("member", &skin, &app, &local);
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    let hovered = draw("member-hover", &skin, &app, &local);
    let (row, _) = hovered_row("member", &idle, &hovered);
    let list = extent(&idle, LIST);
    assert!(row.left > list.left && row.right < list.right, "{list:?}");
}

#[test]
fn only_a_cut_custom_status_has_a_tooltip() {
    let long = "Reading a very long book about the history of small bridges and tunnels";
    for (status, cut) in [(long, true), ("Reading", false)] {
        let app = with_members(common::app_with_history(conversation()), status);
        let local = local_for(&app);
        let mut harness = Harness::sized(Size::new(1280.0, 720.0));
        let mut frame = harness.frame(view(&app, &local));
        let placed = harness.placed(&mut frame);
        let line = placed
            .iter()
            .find(|(text, bounds)| text.starts_with("Reading") && bounds.x > 1000.0)
            .unwrap_or_else(|| panic!("no status in {placed:?}"));
        assert_eq!(line.0.ends_with('…'), cut, "{line:?}");
        assert!(line.1.x + line.1.width <= 1280.0, "{line:?}");

        let position = Point::new(line.1.center_x(), line.1.center_y());
        let moved = Event::Mouse(mouse::Event::CursorMoved { position });
        let _ = harness.event(&mut frame, position, &moved);
        let tree = frame.into_tree();
        let mut frame = harness.frame_after(view(&app, &local), tree);
        assert_eq!(harness.overlay(&mut frame).is_some(), cut, "{status}");
    }
}

#[test]
fn hovered_and_selected_dms_are_neutral_and_not_the_same() {
    let app = common::dm_previews_app();
    let preset = include_str!("../src/theme/crystal_glass.css");
    for (name, css, gap) in [
        ("dm", FLAT.to_owned(), 0),
        ("dm-preset", [preset, FLAT].concat(), 10),
    ] {
        let mut local = local_for(&app);
        let skin = skin(&css);
        let idle = draw(name, &skin, &app, &local);
        local.media.hover(Hovered::Dm(DM_HEDY));
        let hovered = draw(&format!("{name}-hover"), &skin, &app, &local);
        let (row, hover) = hovered_row(name, &idle, &hovered);

        // Ada's DM is open: the only other filled row at the same place of the list.
        let list = extent(&idle, LIST);
        let between = extent(&idle, PANEL).left - list.right;
        assert!(between >= gap, "{name}: {between} px beside the list");
        let column = Area {
            left: row.left + 2,
            right: row.left + 3,
            ..list
        };
        let height = row.bottom - row.top;
        let selected = ink(&idle, column, LIST)
            .into_iter()
            .find(|run| (run[1] - run[0]).abs_diff(height) <= 8)
            .unwrap_or_else(|| panic!("{name}: no selected row"));
        let selected = at(&idle, column.left, u32::midpoint(selected[0], selected[1]));
        println!("{name}: selected {selected:?}");
        assert!(selected[0] > hover[0], "{name}: {selected:?} {hover:?}");
        assert!(
            selected.iter().all(|c| c.abs_diff(selected[0]) <= 1),
            "{name}: {selected:?} has a tint"
        );
    }
}

#[test]
fn the_rail_follows_the_folders_and_names_each_community() {
    let mut app = common::app_with_history(Vec::new());
    let frame: Value = serde_json::from_str(GUILD_CREATE).expect("a guild");
    let mut guild = frame["d"].clone();
    guild["id"] = json!(SECOND.to_string());
    guild["properties"]["id"] = json!(SECOND.to_string());
    guild["properties"]["name"] = json!("Zebra");
    guild["properties"]["icon"] = Value::Null;
    guild["channels"] = json!([]);
    dispatch(&mut app, "GUILD_CREATE", guild);

    for order in [[GUILD, SECOND], [SECOND, GUILD]] {
        let folders = order.map(|id| json!({ "id": -1, "guild_ids": [id.to_string()] }));
        dispatch(
            &mut app,
            "USER_SETTINGS_UPDATE",
            json!({ "guild_folders": folders }),
        );
        // Without images, a community shows its initials.
        let local = Local::default();
        let mut harness = Harness::sized(Size::new(1280.0, 720.0));
        let mut frame = harness.frame(view(&app, &local));
        let placed = harness.placed(&mut frame);
        let icon = |initial: &str| {
            placed
                .iter()
                .find(|(text, bounds)| text == initial && bounds.x < 72.0)
                .map(|(_, bounds)| *bounds)
                .unwrap_or_else(|| panic!("no {initial} in {placed:?}"))
        };
        let (forked, zebra) = (icon("F"), icon("Z"));
        assert_eq!(forked.y < zebra.y, order[0] == GUILD);

        let position = zebra.center();
        let moved = Event::Mouse(mouse::Event::CursorMoved { position });
        let _ = harness.event(&mut frame, position, &moved);
        let tree = frame.into_tree();
        let mut frame = harness.frame_after(view(&app, &local), tree);
        assert!(harness.overlay(&mut frame).is_some(), "the name's tooltip");
    }
}

#[test]
fn hydrated_folder_header_expands_members_and_collapses_without_navigation() {
    use flaxative_ui::UiMessage;
    use flaxative_ui::screens::main;

    let mut app = common::app_with_history(Vec::new());
    let mut local = Local::default();
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let mut guild = serde_json::from_str::<Value>(GUILD_CREATE).expect("guild")["d"].clone();
    guild["id"] = json!(SECOND.to_string());
    guild["properties"]["id"] = json!(SECOND.to_string());
    guild["properties"]["name"] = json!("Zebra");
    guild["properties"]["icon"] = Value::Null;
    guild["channels"] = json!([]);
    dispatch(&mut app, "GUILD_CREATE", guild);
    let icons = |harness: &mut Harness, app: &App, local: &Local| {
        let mut frame = harness.frame(view(app, local));
        harness.placed(&mut frame).into_iter()
            .filter(|(text, bounds)| bounds.x < 72.0 && matches!(text.as_str(), "F" | "Z"))
            .map(|(text, bounds)| (text, bounds.center()))
            .collect::<Vec<_>>()
    };
    let flat = icons(&mut harness, &app, &local);
    assert_eq!(flat.len(), 2);
    let header = flat[0].1;
    dispatch(&mut app, "USER_SETTINGS_UPDATE", json!({"guild_folders": [
        {"id": 3, "guild_ids": []},
        {"id": 4, "guild_ids": ["999", "bad"]},
        {"id": 7, "name": "Workshop", "color": 1234, "icon": "folder", "flags": 0,
         "guild_ids": [SECOND.to_string(), GUILD.to_string(), SECOND.to_string()]}
    ]}));
    // No pictures cached yet. The first two cells are the guild initials in saved order.
    let collapsed = icons(&mut harness, &app, &local);
    assert_eq!(collapsed.len(), 2);
    assert_eq!(collapsed[0].0, "Z");
    assert_eq!(collapsed[1].0, "F");
    assert!((collapsed[1].1.x - collapsed[0].1.x - 21.0).abs() < 1.0);
    assert!((collapsed[1].1.y - collapsed[0].1.y).abs() < 1.0);
    for expanded in [true, false] {
        let mut frame = harness.frame(view(&app, &local));
        let click = harness.click(&mut frame, header, mouse::Button::Left);
        drop(frame);
        let toggle = click.into_iter().find_map(|event| match event {
            UiMessage::Main(message @ main::Message::ToggleGuildFolder(_, 7)) => Some(message),
            _ => None,
        }).expect("real folder hit target");
        assert!(main::update(&mut local, toggle, &app).is_empty());
        let shown = icons(&mut harness, &app, &local);
        if expanded {
            assert_eq!(shown.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Z", "F"]);
            let mut frame = harness.frame(view(&app, &local));
            let click = harness.click(&mut frame, shown[0].1, mouse::Button::Left);
            assert!(click.iter().any(|event| matches!(event,
                UiMessage::Main(main::Message::SelectGuild(Some(id))) if *id == SECOND)));
        } else {
            assert_eq!(shown, collapsed);
        }
    }
    dispatch(&mut app, "USER_SETTINGS_UPDATE", json!({"guild_folders": []}));
    assert_eq!(icons(&mut harness, &app, &local).len(), 2);
}

#[test]
fn folder_thumbnail_uses_the_rail_picture_and_zero_color_keeps_a_visible_glyph() {
    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::screens::main;

    let mut app = common::app_with_history(Vec::new());
    let mut local = Local::default();
    let record = app.guilds.by_id.get_mut(&GUILD).expect("Forked");
    record.guild.icon = Some("0f1e2d3c".to_owned());
    let settings = |flags: u32| json!({"guild_folders": [{
        "id": 7, "color": 0, "icon": "folder", "flags": flags,
        "guild_ids": [GUILD.to_string()]
    }]});
    dispatch(&mut app, "USER_SETTINGS_UPDATE", settings(0));
    let model = main::model_with(&app, &local.member_list);
    let guild = model.guilds.iter().find(|g| g.id == GUILD).unwrap();
    let url = guild.icon.as_ref().unwrap().still.clone();
    assert!(main::media::wanted(&model, &app, &local).0.contains(&url));
    let tile = RgbaImage::from_pixel(64, 64, image::Rgba([255, 0, 212, 255]));
    local.media.images.insert(url, LoadedImage::Still(tile));

    let preview = Offscreen::tiny_skia().render(view(&app, &local), SIZE);
    let magenta = |frame: &RgbaImage| {
        bounds(frame, |x, y| x < 72 && close(at(frame, x, y), [255, 0, 212], 2))
    };
    let cell = magenta(&preview).expect("the cached guild icon in the top left cell");
    assert!((18..=20).contains(&(cell.right - cell.left)));
    assert!((18..=20).contains(&(cell.bottom - cell.top)));

    // SHOW_ICON_WHEN_COLLAPSED uses the same glyph as the expanded header.
    dispatch(&mut app, "USER_SETTINGS_UPDATE", settings(1));
    let glyph = Offscreen::tiny_skia().render(view(&app, &local), SIZE);
    assert!(magenta(&glyph).is_none());
    let center = at(&glyph, cell.left + 20, cell.top + 20);
    assert!(center.iter().all(|component| *component > 170), "{center:?}");

    let toggle = main::Message::ToggleGuildFolder(flaxative_core::AccountKey::FIRST, 7);
    assert!(main::update(&mut local, toggle, &app).is_empty());
    let expanded = Offscreen::tiny_skia().render(view(&app, &local), SIZE);
    let full = magenta(&expanded).expect("the guild inside the open folder");
    assert!((43..=45).contains(&(full.right - full.left)));
    let x = u32::midpoint(full.left, full.right);
    let y = u32::midpoint(full.top, full.bottom) - 54;
    assert!(at(&expanded, x, y).iter().all(|component| *component > 170));
    // The 52 px backing ends before the 72 px rail's outer indicators.
    assert_ne!(at(&expanded, x + 25, y), at(&expanded, x + 28, y));
}
