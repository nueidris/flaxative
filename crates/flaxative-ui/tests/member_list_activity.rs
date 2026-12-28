//! The member list's Activity section (game icons spec §7.8, Charles 2026-11-29): above the
//! groups, a header "Activity — N" and one card per member playing (the most recently started
//! first, those without a start last, by name; each member once), at most three until "Show
//! all (N)"; a card is the member's avatar and name, the game, the green controller and the
//! clock, and the game's 64 px picture at its right end (the cover, else the icon enlarged,
//! else the glyph; the glyph on a server without game icons); it behaves as the member's row.
//! The member rows show the game on one muted line (a controller and its name), no clock and
//! no picture. The list's height and the rows near the viewport count the section as drawn;
//! the pictures are asked for only for the cards near the viewport, each URL once, through
//! the restricted loader; the glyph while the cover loads, the icon once it failed or was
//! refused, then the glyph.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::images::ImageState;
use flaxative_ui::images::{
    ImageError, ImageLoader, Images, LoadedImage, Message as ImageMessage, Picture,
    RestrictedBytes, RestrictedKind,
};
use flaxative_ui::screens::main::member_list::{self, ListKind, MemberViewport};
use flaxative_ui::screens::main::{
    self, MemberGroupModel, MemberModel, media, menus, status_popout,
};
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::game_icon::{
    self, COVER_REQUEST, GameIconSize, GameIconSlot, ICON_REQUEST,
};
use fluxer_proto::models::{GameIcon, IconHash, IconSource};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp};
use iced::futures::future::BoxFuture;
use iced::widget::image::Handle;
use iced::{Point, Rectangle, mouse};
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::{
    ADA, CHARLIE, GENERAL, GUILD, app_with_history, app_with_history_in_zone, dispatch, user,
};
use headless::{Harness, pixel};

const PRESENCE_ICON: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_icon.json");
/// The fixture presence's icon: "Example Quest", a blue Q on the devserver.
const QUEST_HASH: &str = "3f9c0a7d12e4b8a6";
/// The Q's blue (`fluxer_devserver::images::game_icon_fixture_files`).
const QUEST_BLUE: [u8; 3] = [0x3b, 0x82, 0xf6];
/// The made-up cover picture of "Example Quest" (#1523).
const COVER_HASH: &str = "6a1e5c3b9d07f24e";
/// 2026-11-21T19:00:00Z, 30 minutes after the fixture's start.
const T0: i64 = 1_795_287_600_000;
/// The list's left padding, the card's 12 px padding at the sides and its 6 px above and
/// below, its three tight lines (16 + 18 + 14 px), the picture as tall as them, and the card's
/// height (the lines and the padding).
const LIST_X: f32 = 8.0;
const CARD_PAD: f32 = 12.0;
const CARD_PAD_Y: f32 = 6.0;
const NAME_LINE: f32 = 16.0;
const GAME_LINE: f32 = 18.0;
const CLOCK_LINE: f32 = 14.0;
const TEXT_H: f32 = NAME_LINE + GAME_LINE + CLOCK_LINE;
const TILE: usize = 48;
const CARD_H: f32 = 60.0;

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("a timestamp")
}

fn presence(app: &mut App, edit: impl FnOnce(&mut Value)) {
    let mut frame: Value = serde_json::from_str(PRESENCE_ICON).expect("fixture frame");
    edit(&mut frame["d"]);
    let event =
        GatewayEvent::from_dispatch("PRESENCE_UPDATE", frame["d"].clone()).expect("a presence");
    app.apply(CoreEvent::Gateway(event));
}

/// Logged in as charlie in #general at [`T0`], ada playing "Example Quest" with its icon as
/// `edit` leaves her presence; the server has game icons when `game_icons`.
fn app_with(game_icons: bool, edit: impl FnOnce(&mut Value)) -> App {
    // The settings loaded, so that the games settings take changes.
    let mut app = app_with_history_in_zone(0, Vec::new());
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    app.session.game_icons = game_icons;
    presence(&mut app, edit);
    app
}

/// The same scene with nobody playing.
fn nobody_playing() -> App {
    let mut app = app_with_history_in_zone(0, Vec::new());
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    app.session.game_icons = true;
    app
}

fn quest_icon() -> GameIcon {
    GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse(QUEST_HASH).expect("hash"),
        cover: None,
    }
}

/// "Example Quest" with its cover picture (#1523).
fn quest_with_cover() -> GameIcon {
    quest_icon().with_cover(IconHash::parse(COVER_HASH).expect("hash"))
}

/// Gives ada's presence the cover picture too.
fn with_cover(d: &mut Value) {
    d["activities"][0]["icon"]["cover"] = json!(COVER_HASH);
}

/// Takes the start out of ada's presence.
fn no_start(d: &mut Value) {
    d["activities"][0]
        .as_object_mut()
        .expect("an activity")
        .remove("started_at");
}

/// The URL the card asks for `icon`'s icon on `app`'s media host.
fn row_url(app: &App, icon: &GameIcon) -> Url {
    let endpoints = status_popout::endpoints(app).expect("logged in");
    flaxative_core::media_urls::game_icon(endpoints, icon, ICON_REQUEST).expect("a media host")
}

/// The URL the card asks for `icon`'s cover on `app`'s media host.
fn row_cover_url(app: &App, icon: &GameIcon) -> Url {
    let endpoints = status_popout::endpoints(app).expect("logged in");
    flaxative_core::media_urls::game_cover(endpoints, icon, COVER_REQUEST).expect("a cover")
}

fn row_of(app: &App, user_id: u64) -> MemberModel {
    main::model(app)
        .members
        .iter()
        .flat_map(|members| members.members().cloned().collect::<Vec<_>>())
        .find(|member| member.user_id == Snowflake(user_id))
        .unwrap_or_else(|| panic!("no row for {user_id}"))
}

fn groups(app: &App) -> Vec<MemberGroupModel> {
    main::model(app).members.expect("the member list").groups()
}

/// The top of the Activity section's card `index` in the list drawn alone at (0, 0): the
/// header (32 px), then 60 px cards 8 px apart.
fn card_top(index: usize) -> f32 {
    32.0 + (CARD_H + 8.0) * index as f32
}

/// A member row's slot in a community's list (member list ranges spec §5.1).
const SLOT: f32 = 44.0;

/// Each row's user, top and height in the list as drawn: the Activity section (when a member
/// plays), then a 32 px header before each group and a 44 px slot per member, nothing between
/// them; each row centred in its slot.
fn row_tops(groups: &[MemberGroupModel], expanded: bool) -> Vec<(Snowflake, f32, f32)> {
    let mut rows = Vec::new();
    let section = member_list::activity_height(groups, expanded);
    let mut y = section;
    for group in groups {
        y += 32.0;
        for member in &group.members {
            let height = member_list::row_height(member, ListKind::Community);
            rows.push((member.user_id, y + (SLOT - height) / 2.0, height));
            y += SLOT;
        }
    }
    rows
}

/// Where the slot of a row placed at `top`, `height` by [`row_tops`] ends.
fn slot_end(top: f32, height: f32) -> f32 {
    top + height + (SLOT - height) / 2.0
}

/// The top-left corner of `user_id`'s 48 px picture in the Activity section of the list drawn
/// alone at (0, 0): at the card's right end, 12 px from it, and 6 px below its top (level
/// with the first line's top).
fn tile_corner(groups: &[MemberGroupModel], user_id: u64) -> (usize, usize) {
    let index = member_list::activity_members(groups)
        .iter()
        .position(|member| member.user_id == Snowflake(user_id))
        .expect("a card");
    let x = LIST_X + member_list::ROW_WIDTH - CARD_PAD - TILE as f32;
    let y = card_top(index) + CARD_PAD_Y;
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (x as usize, y as usize)
}

/// The member list of `app` drawn alone, with `local`'s images and list state.
fn list<'a>(
    app: &App,
    groups: &'a [MemberGroupModel],
    local: &Local,
) -> flaxative_ui::Element<'a, main::Message> {
    member_list::view_groups(
        app,
        groups,
        ListKind::Community,
        &local.media,
        &local.fonts,
        &local.member_list,
        Some(GUILD),
        Some(GENERAL),
    )
}

/// The member list of `app` drawn alone, as RGBA rows, with `local`'s images.
fn draw_list(app: &App, local: &Local) -> Vec<u8> {
    let groups = groups(app);
    let mut harness = Harness::new();
    let frame = harness.frame(list(app, &groups, local));
    harness.draw(&frame, Point::new(800.0, 500.0), "member_list_activity")
}

/// The texts of the member list of `app` drawn alone, with their bounds.
fn placed_in(app: &App, local: &Local) -> Vec<(String, Rectangle)> {
    let groups = groups(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(app, &groups, local));
    harness.placed(&mut frame)
}

fn find<'p>(placed: &'p [(String, Rectangle)], text: &str) -> Vec<&'p Rectangle> {
    placed
        .iter()
        .filter(|(shown, _)| shown == text)
        .map(|(_, bounds)| bounds)
        .collect()
}

fn close(actual: [u8; 4], expected: [u8; 3], what: &str) {
    let near = actual[..3]
        .iter()
        .zip(expected)
        .all(|(a, e)| a.abs_diff(e) <= 3);
    assert!(near, "{what}: {actual:?} is not {expected:?}");
}

fn rgb(color: iced::Color) -> [u8; 3] {
    let [r, g, b, _] = color.into_rgba8();
    [r, g, b]
}

/// The Q icon as the devserver serves it, decoded.
fn quest_picture() -> image::RgbaImage {
    fluxer_devserver::images::game_icon_picture('Q', QUEST_BLUE)
}

/// The Q cover picture as the devserver serves it, decoded (#1523).
fn cover_picture() -> image::RgbaImage {
    fluxer_devserver::images::game_cover_picture('Q', QUEST_BLUE)
}

/// Whether `p` is the cover's lower half: its blue darkened (the icon is `QUEST_BLUE`
/// throughout its edge).
fn is_dark_cover_blue(p: [u8; 4]) -> bool {
    p[2] > 90 && p[2] < 190 && p[2] > p[0] + 50 && p[2] > p[1] + 30
}

/// A player of [`players`]: their name, game, start (ms before [`T0`]) and icon hash.
struct Player {
    name: &'static str,
    game: &'static str,
    started: Option<i64>,
    icon: Option<u64>,
}

const FIRST: u64 = 1_554_250_000_000_000_000;

/// A list of online members after the fixture's, the `i`th (id `FIRST + i`) as `players[i]`
/// says, and `idle` more who play nothing; the server has game icons, the clock at [`T0`].
fn players(players: &[Player], idle: u64) -> App {
    let mut app = app_with_history(Vec::new());
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    app.session.game_icons = true;
    let count = players.len() as u64 + idle;
    let items: Vec<Value> = std::iter::once(json!({"group": {"id": "online", "count": count}}))
        .chain((0..count).map(|i| {
            let id = (FIRST + i).to_string();
            let player = players.get(i as usize);
            let activities = player.map_or_else(Vec::new, |player| {
                let mut activity = json!({"type": 0, "name": player.game});
                if let Some(started) = player.started {
                    activity["started_at"] = json!(T0 - started);
                }
                if let Some(icon) = player.icon {
                    activity["icon"] = json!({"source": "steam", "hash": format!("{icon:016x}")});
                }
                vec![activity]
            });
            let name = player.map_or_else(|| format!("Idle {i:04}"), |p| p.name.to_owned());
            json!({"member": {
                "user": {
                    "id": id,
                    "username": format!("user{i:04}"),
                    "discriminator": "0000",
                    "global_name": name,
                    "avatar": null,
                    "bot": false,
                    "system": false,
                    "flags": 0,
                },
                "nick": null,
                "avatar": null,
                "roles": [],
                "joined_at": "2026-10-02T18:04:11.000Z",
                "mute": false,
                "deaf": false,
                "presence": {
                    "user": {"id": id},
                    "status": "online",
                    "custom_status": null,
                    "activities": activities,
                },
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
            "member_count": count,
            "online_count": count,
            "groups": [{"id": "online", "count": count}],
            "ops": [{"op": "SYNC", "range": [0, count], "items": items}],
        },
    });
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    app
}

/// Four players: Zed since 5 min, Amy without a start, Bea since 50 min, Cy since 1 min.
fn four_players() -> App {
    players(
        &[
            Player {
                name: "Zed",
                game: "Example Quest",
                started: Some(5 * 60_000),
                icon: Some(1),
            },
            Player {
                name: "Amy",
                game: "Example Farm",
                started: None,
                icon: None,
            },
            Player {
                name: "Bea",
                game: "Example Racer",
                started: Some(50 * 60_000),
                icon: Some(2),
            },
            Player {
                name: "Cy",
                game: "Example Glider",
                started: Some(60_000),
                icon: Some(3),
            },
        ],
        2,
    )
}

/// The names on the Activity cards, in order.
fn card_names(app: &App) -> Vec<String> {
    member_list::activity_members(&groups(app))
        .iter()
        .map(|member| member.name.clone())
        .collect()
}

#[test]
fn section_absent_without_players() {
    let app = nobody_playing();
    let groups = groups(&app);
    assert_eq!(member_list::activity_count(&groups), 0);
    assert_eq!(member_list::activity_height(&groups, false), 0.0);
    assert_eq!(member_list::activity_height(&groups, true), 0.0);
    let placed = placed_in(&app, &Local::default());
    assert!(
        !placed.iter().any(|(text, _)| text.starts_with("Activity")),
        "{placed:?}"
    );
    // The first group's header where it always was: the list's top.
    let (_, header) = placed
        .iter()
        .find(|(text, _)| text.contains(" — "))
        .expect("a header");
    assert_eq!(
        header.y, 12.0,
        "the header's 12 px padding at the list's top"
    );
}

#[test]
fn header_counts_the_players_and_the_card_shows_the_game() {
    let app = app_with(true, with_cover);
    let ada = row_of(&app, ADA);
    let placed = placed_in(&app, &Local::default());
    let header = find(&placed, "Activity — 1");
    assert_eq!(header.len(), 1, "{placed:?}");
    assert_eq!((header[0].x, header[0].y), (LIST_X + 8.0, 12.0));
    // The card: the name after the 16 px avatar, the game, the clock after the controller,
    // the three lines (16 + 18 + 14 px) stacked tight from the card's padding, level with
    // the 48 px picture.
    let top = card_top(0);
    let name = find(&placed, &ada.name);
    let card_name = name
        .iter()
        .find(|bounds| bounds.y < top + CARD_H)
        .expect("the name on the card");
    assert_eq!(card_name.x, LIST_X + CARD_PAD + 16.0 + 6.0);
    assert_eq!(card_name.y, top + CARD_PAD_Y);
    let game = find(&placed, "Example Quest");
    let card_game = game
        .iter()
        .find(|bounds| bounds.y < top + CARD_H)
        .expect("the game on the card");
    assert_eq!(card_game.x, LIST_X + CARD_PAD);
    assert_eq!(card_game.y, top + CARD_PAD_Y + NAME_LINE);
    let clock = find(&placed, "30:00");
    assert_eq!(clock.len(), 1, "the clock on the card only: {placed:?}");
    assert_eq!(clock[0].x, LIST_X + CARD_PAD + 14.0 + 4.0);
    assert_eq!(clock[0].y, top + CARD_PAD_Y + NAME_LINE + GAME_LINE);
    // Each line as tall as its constant, and the last ending where the picture does.
    assert_eq!(
        (card_name.height, card_game.height, clock[0].height),
        (NAME_LINE, GAME_LINE, CLOCK_LINE)
    );
    assert_eq!(member_list::CARD_TEXT_HEIGHT, TEXT_H);
    assert_eq!(GameIconSize::Activity.edge(), TEXT_H);
    assert_eq!(GameIconSize::Activity.radius(), 6.0);
    assert_eq!(member_list::CARD_HEIGHT, TEXT_H + 2.0 * CARD_PAD_Y);
    // The picture in the layout: a 48 px square, its top the first line's, its bottom the
    // last line's, 12 px from the card's right end.
    let groups_now = groups(&app);
    let mut harness = Harness::new();
    let frame = harness.frame(list(&app, &groups_now, &Local::default()));
    let (tile_x, tile_y) = tile_corner(&groups_now, ADA);
    let tile = absolute_bounds(frame.node())
        .into_iter()
        .find(|bounds| {
            bounds.width == TEXT_H
                && bounds.height == TEXT_H
                && bounds.x == tile_x as f32
                && bounds.y == tile_y as f32
        })
        .expect("the picture's square in the layout");
    assert_eq!(tile.y, card_name.y, "the picture's top is the first line's");
    assert_eq!(
        tile.y + tile.height,
        clock[0].y + clock[0].height,
        "the picture's bottom is the last line's"
    );
    assert_eq!(
        LIST_X + member_list::ROW_WIDTH - (tile.x + tile.width),
        CARD_PAD
    );
    // Every line ends 12 px before the picture.
    let (tile_x, _) = tile_corner(&groups(&app), ADA);
    for bounds in [card_name, card_game, &clock[0]] {
        assert!(
            bounds.x + bounds.width <= tile_x as f32 - 12.0 + 0.5,
            "{bounds:?}"
        );
    }
    // No start: the controller alone, no clock anywhere.
    let app = app_with(true, no_start);
    let placed = placed_in(&app, &Local::default());
    assert!(
        !placed.iter().any(|(text, _)| text.contains(':')),
        "{placed:?}"
    );
    assert_eq!(find(&placed, "Activity — 1").len(), 1);
}

/// The card's three lines hold their glyphs (Charles 2026-11-29: tight lines, nothing cut).
/// Each line's text drawn unclipped in a box of its line's height: letters with ascenders and
/// descenders (and the clock's digits) ink only rows inside the box; an accent over a capital
/// reaches at most 2 px above it (the lines are not clipped, so it is drawn, in the card's
/// 6 px padding or the line above), never below.
#[test]
fn the_card_lines_hold_their_glyphs() {
    use flaxative_ui::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
    use iced::widget::{Column, container, text};
    assert_eq!(
        (
            member_list::CARD_NAME_LINE_HEIGHT,
            member_list::GAME_LINE_HEIGHT,
            member_list::CLOCK_LINE_HEIGHT
        ),
        (NAME_LINE, GAME_LINE, CLOCK_LINE)
    );
    // (sample, size, line, font, how far above the box its ink may reach)
    let lines = [
        (
            "bdfhklgjpqy|",
            member_list::CARD_NAME_SIZE,
            NAME_LINE,
            FONT_SANS_MEDIUM,
            0,
        ),
        (
            "ÅÉÖÑgjpqy",
            member_list::CARD_NAME_SIZE,
            NAME_LINE,
            FONT_SANS_MEDIUM,
            2,
        ),
        (
            "bdfhklgjpqy|",
            member_list::GAME_SIZE,
            GAME_LINE,
            FONT_SANS_SEMIBOLD,
            0,
        ),
        (
            "ÅÉÖÑgjpqy",
            member_list::GAME_SIZE,
            GAME_LINE,
            FONT_SANS_SEMIBOLD,
            2,
        ),
        (
            "0:00 1:47:31",
            member_list::CLOCK_SIZE,
            CLOCK_LINE,
            FONT_MONO,
            0,
        ),
    ];
    // Each in its box, 40 px of black above and below it, white on black.
    const ROOM: f32 = 40.0;
    let mut column = Column::new();
    let mut boxes = Vec::new();
    let mut y = 0.0;
    for (sample, size, line, font, above) in lines {
        y += ROOM;
        boxes.push((sample, y, line, above));
        column = column
            .push(container(iced::widget::Space::new()).height(ROOM))
            .push(
                container(
                    text(sample)
                        .size(size)
                        .line_height(iced::Pixels(line))
                        .font(font)
                        .color(iced::Color::WHITE),
                )
                .height(line),
            );
        y += line;
    }
    let element: flaxative_ui::Element<'_, main::Message> = container(column)
        .width(400.0)
        .style(|_: &Theme| container::Style {
            background: Some(iced::Color::BLACK.into()),
            ..container::Style::default()
        })
        .into();
    let mut harness = Harness::new();
    let frame = harness.frame(element);
    let pixels = harness.draw(&frame, Point::new(800.0, 500.0), "card_lines_glyphs");
    let ink = |py: usize| (0..400).any(|px| pixel(&pixels, px, py)[..3].iter().any(|v| *v > 24));
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    for (sample, top, line, above) in boxes {
        let (top, bottom) = (top as usize, (top + line) as usize);
        let inked: Vec<usize> = (top - 20..bottom + 20).filter(|&py| ink(py)).collect();
        assert!(!inked.is_empty(), "{sample:?}: no ink");
        assert!(
            inked.iter().all(|&py| (top - above..bottom).contains(&py)),
            "{sample:?}: ink on rows {inked:?}, the line is {top}..{bottom}"
        );
    }
}

/// A card whose name and game have accented capitals and descenders: the accents are drawn
/// above the tight lines, and no text pixel lies outside the card. (This software renderer
/// does not clip text at a container's bounds, so it would draw them through a clip too; that
/// nothing cuts them on the GPU is the card's code: its lines are not clipped.)
#[test]
fn accents_and_descenders_stay_inside_the_card() {
    let drawn = |game: &'static str| {
        let app = players(
            &[Player {
                name: "Émile Ågren",
                game,
                started: Some(30 * 60_000),
                icon: None,
            }],
            0,
        );
        let groups = groups(&app);
        let mut harness = Harness::new();
        let frame = harness.frame(list(&app, &groups, &Local::default()));
        let pixels = harness.draw(&frame, Point::new(800.0, 500.0), "card_accents");
        (pixels, tile_corner(&groups, FIRST).0)
    };
    let (pixels, tile_left) = drawn("Ōkami Égjpq");
    let surface = rgb(Theme::DARK.colors().background_secondary_alt);
    let list_colour = rgb(Theme::DARK.colors().background_secondary);
    let near = |p: [u8; 4], c: [u8; 3]| p[..3].iter().zip(c).all(|(a, e)| a.abs_diff(e) <= 3);
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (top, bottom, text_left) = (
        card_top(0) as usize,
        (card_top(0) + CARD_H) as usize,
        (LIST_X + CARD_PAD) as usize,
    );
    let columns = text_left..tile_left - 12;
    // Outside the card, above and below its text column: the list's colour only.
    for py in (top - 4..top).chain(bottom..bottom + 2) {
        for px in columns.clone() {
            assert!(
                near(pixel(&pixels, px, py), list_colour),
                "ink outside the card at ({px}, {py})"
            );
        }
    }
    // The name's accent: drawn in the 2 px above its line (the card's padding).
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let name_top = top + CARD_PAD_Y as usize;
    let accent = (name_top - 2..name_top)
        .flat_map(|py| columns.clone().map(move |px| (px, py)))
        .any(|(px, py)| !near(pixel(&pixels, px, py), surface));
    assert!(accent, "the É's accent above the name line");
    // The game's: the same card with "Okami Egjpq" differs in the 2 px above the game's
    // line, where the accents are drawn (over the name line's last rows).
    let (plain, _) = drawn("Okami Egjpq");
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let game_top = name_top + NAME_LINE as usize;
    let differs = (game_top - 2..game_top)
        .flat_map(|py| columns.clone().map(move |px| (px, py)))
        .any(|(px, py)| pixel(&pixels, px, py) != pixel(&plain, px, py));
    assert!(differs, "the Ō's and É's accents above the game line");
}

#[test]
fn the_card_draws_the_cover_at_its_right_end() {
    let app = app_with(true, with_cover);
    let mut local = Local::default();
    local.media.images.insert(
        row_cover_url(&app, &quest_with_cover()),
        LoadedImage::Still(cover_picture()),
    );
    let pixels = draw_list(&app, &local);
    let (x, y) = tile_corner(&groups(&app), ADA);
    assert_eq!((x, y), (196, 38), "8 + 248 - 12 - 48; 32 + 6");
    // Inside, near its lower corners and its middle: the picture (bottom: dark blue).
    for (dx, dy) in [(5, 42), (43, 42), (24, 44)] {
        let inside = pixel(&pixels, x + dx, y + dy);
        assert!(is_dark_cover_blue(inside), "({dx}, {dy}): {inside:?}");
    }
    // Just outside it, right and below: the card's surface.
    let surface = rgb(Theme::DARK.colors().background_secondary_alt);
    for (px, py) in [(x + 50, y + 24), (x + 24, y + 50)] {
        close(
            pixel(&pixels, px, py),
            surface,
            "the card around the picture",
        );
    }
    // The card on the list: the list's colour 2 px left of it, the card's inside it.
    let list = rgb(Theme::DARK.colors().background_secondary);
    // 60 px tall (the lines and 6 px above and below), the picture 6 px from its top and its
    // bottom (12 px from its right end): the card's surface between the picture and each
    // edge, the list's colour just past them.
    assert_eq!(member_list::CARD_HEIGHT, CARD_H);
    let top = card_top(0) as usize;
    let bottom = top + CARD_H as usize;
    assert_eq!((y - top, bottom - (y + TILE)), (6, 6));
    for py in [top, y - 3, y - 1, y + TILE, y + TILE + 3, bottom - 1] {
        close(
            pixel(&pixels, x + 24, py),
            surface,
            &format!("the card at {py}, above or below the picture"),
        );
    }
    for py in [top - 1, bottom] {
        close(
            pixel(&pixels, x + 24, py),
            list,
            &format!("the list at {py}, past the card's top or bottom"),
        );
    }
    close(pixel(&pixels, 5, 60), list, "the list left of the card");
    close(pixel(&pixels, 12, 60), surface, "the card's padding");
}

#[test]
fn cards_are_ordered_and_each_member_once() {
    let app = four_players();
    // The most recent start first (Cy 1 min, Zed 5 min, Bea 50 min), Amy (no start) last.
    assert_eq!(card_names(&app), ["Cy", "Zed", "Bea", "Amy"]);
    // Without a start, by name.
    let app = players(
        &[
            Player {
                name: "Kit",
                game: "Example Mine",
                started: None,
                icon: None,
            },
            Player {
                name: "Ann",
                game: "Example Ark",
                started: None,
                icon: None,
            },
            Player {
                name: "Max",
                game: "Example Farm",
                started: Some(1_000),
                icon: None,
            },
        ],
        0,
    );
    assert_eq!(card_names(&app), ["Max", "Ann", "Kit"]);
    // A member in two groups (a hoisted role and Online, as a stale list could send) has one
    // card.
    let mut groups = groups(&four_players());
    let cy = groups[0]
        .members
        .iter()
        .find(|member| member.name == "Cy")
        .cloned()
        .expect("cy");
    groups.push(MemberGroupModel {
        label: "Moderators".to_owned(),
        count: 1,
        members: vec![cy],
        icon: None,
    });
    let names: Vec<&str> = member_list::activity_members(&groups)
        .iter()
        .map(|member| member.name.as_str())
        .collect();
    assert_eq!(names, ["Cy", "Zed", "Bea", "Amy"]);
    assert_eq!(member_list::activity_count(&groups), 4);
}

#[test]
fn three_cards_then_show_all_and_show_less() {
    let app = four_players();
    let groups = groups(&app);
    let mut local = Local::default();
    let texts = |local: &Local| -> Vec<String> {
        placed_in(&app, local)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    };
    let shown = texts(&local);
    assert!(shown.contains(&"Activity — 4".to_owned()), "{shown:?}");
    assert!(shown.contains(&"Show all (4)".to_owned()), "{shown:?}");
    // Amy's card is the fourth: not drawn (her row still is, once).
    assert_eq!(shown.iter().filter(|text| *text == "Amy").count(), 1);
    assert_eq!(shown.iter().filter(|text| *text == "Cy").count(), 2);
    // Three 60 px cards 8 px apart, then "Show all (4)" 8 px under them (28 px).
    assert_eq!(
        member_list::activity_height(&groups, false),
        32.0 + 3.0 * CARD_H + 2.0 * 8.0 + 8.0 + 28.0
    );
    assert_eq!(member_list::activity_height(&groups, false), 264.0);
    // The button's press expands the section, for this window only.
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(&app, &groups, &local));
    let button_y = card_top(3) + 14.0;
    let pressed = harness.click(&mut frame, Point::new(100.0, button_y), mouse::Button::Left);
    assert!(
        pressed
            .iter()
            .any(|message| matches!(message, main::Message::MemberListActivityExpanded(true))),
        "{pressed:?}"
    );
    let _ = main::update(
        &mut local,
        main::Message::MemberListActivityExpanded(true),
        &app,
    );
    assert!(local.member_list.activity_expanded());
    let shown = texts(&local);
    assert!(shown.contains(&"Show less".to_owned()), "{shown:?}");
    assert_eq!(shown.iter().filter(|text| *text == "Amy").count(), 2);
    assert_eq!(
        member_list::activity_height(&groups, true),
        32.0 + 4.0 * CARD_H + 3.0 * 8.0 + 8.0 + 28.0
    );
    assert_eq!(member_list::activity_height(&groups, true), 332.0);
    // "Show less" goes back to three.
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(&app, &groups, &local));
    let pressed = harness.click(
        &mut frame,
        Point::new(100.0, card_top(4) + 14.0),
        mouse::Button::Left,
    );
    assert!(
        pressed
            .iter()
            .any(|message| matches!(message, main::Message::MemberListActivityExpanded(false))),
        "{pressed:?}"
    );
    let _ = main::update(
        &mut local,
        main::Message::MemberListActivityExpanded(false),
        &app,
    );
    assert_eq!(
        texts(&local).iter().filter(|text| *text == "Amy").count(),
        1
    );
    // Three players: no button.
    let three = players(
        &[
            Player {
                name: "Kit",
                game: "Example Mine",
                started: None,
                icon: None,
            },
            Player {
                name: "Ann",
                game: "Example Ark",
                started: None,
                icon: None,
            },
            Player {
                name: "Max",
                game: "Example Farm",
                started: None,
                icon: None,
            },
        ],
        0,
    );
    let shown: Vec<String> = placed_in(&three, &Local::default())
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    assert!(
        !shown.iter().any(|text| text.starts_with("Show")),
        "{shown:?}"
    );
    assert_eq!(
        member_list::activity_height(&self::groups(&three), false),
        32.0 + 3.0 * CARD_H + 2.0 * 8.0
    );
    assert_eq!(
        member_list::activity_height(&self::groups(&three), false),
        228.0
    );
}

/// The profile a click opens: the user, the guild and the bounds it is anchored to.
type Opened = (Snowflake, Option<Snowflake>, Rectangle);

/// What a left click and a right press at `at` publish, as the profile it opens and the menu
/// target (the click's bounds and the press's position aside).
fn click_and_menu(app: &App, at: Point) -> (Option<Opened>, Option<menus::Target>) {
    let groups = groups(app);
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(app, &groups, &local));
    let moved = iced::Event::Mouse(mouse::Event::CursorMoved { position: at });
    let _ = harness.event(&mut frame, at, &moved);
    let left = harness.click(&mut frame, at, mouse::Button::Left);
    let profile = left.iter().find_map(|message| match message {
        main::Message::OpenProfile {
            user_id,
            guild_id,
            bounds,
        } => Some((*user_id, *guild_id, *bounds)),
        _ => None,
    });
    let right = harness.click(&mut frame, at, mouse::Button::Right);
    let menu = right.iter().find_map(|message| match message {
        main::Message::Menus(menus::Message::Open { target, .. }) => Some(*target),
        _ => None,
    });
    (profile, menu)
}

#[test]
fn a_card_opens_what_the_row_opens() {
    let app = app_with(true, with_cover);
    let rows = row_tops(&groups(&app), false);
    let (_, top, height) = rows
        .iter()
        .find(|(id, _, _)| id.0 == ADA)
        .copied()
        .expect("ada's row");
    let (card_profile, card_menu) = click_and_menu(&app, Point::new(100.0, card_top(0) + 30.0));
    let (row_profile, row_menu) = click_and_menu(&app, Point::new(100.0, top + height / 2.0));
    let (card_user, card_guild, card_bounds) = card_profile.expect("the card opens a profile");
    let (row_user, row_guild, _) = row_profile.expect("the row opens a profile");
    assert_eq!((card_user, card_guild), (row_user, row_guild));
    assert_eq!(card_user, Snowflake(ADA));
    // Anchored to the card.
    assert_eq!(
        (
            card_bounds.x,
            card_bounds.y,
            card_bounds.width,
            card_bounds.height
        ),
        (LIST_X, card_top(0), member_list::ROW_WIDTH, CARD_H)
    );
    assert_eq!(card_menu, row_menu);
    assert!(card_menu.is_some(), "the user menu");
    // The pointer over the card enters its hover, which highlights it.
    let groups = groups(&app);
    let mut harness = Harness::new();
    let local = Local::default();
    let mut frame = harness.frame(list(&app, &groups, &local));
    let at = Point::new(100.0, card_top(0) + 30.0);
    let entered = harness.event(
        &mut frame,
        at,
        &iced::Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    let card = media::Hovered::ActivityCard(Snowflake(ADA));
    assert!(
        entered
            .iter()
            .any(|message| matches!(message, main::Message::Hover(target) if *target == card)),
        "{entered:?}"
    );
    let idle = draw_list(&app, &local);
    let mut hovered = Local::default();
    hovered.media.hover(card);
    let lit = draw_list(&app, &hovered);
    let (px, py) = (14, card_top(0) as usize + 4);
    assert_ne!(
        pixel(&idle, px, py),
        pixel(&lit, px, py),
        "the card is highlighted"
    );
    // Nothing else changes: the rows below are the same.
    let below = card_top(1) as usize + 40;
    assert_eq!(pixel(&idle, 100, below), pixel(&lit, 100, below));
}

#[test]
fn the_row_shows_the_game_on_one_muted_line() {
    // With a custom status the status keeps the one line under the name, and the game is a
    // 12 px glyph at the row's end (member list ranges spec §5.2).
    for (status, height) in [(None, 42.0), (Some("heads down"), 42.0)] {
        let app = app_with(true, |d| {
            with_cover(d);
            if let Some(text) = status {
                d["custom_status"] = json!({
                    "text": text, "expires_at": null, "emoji_id": null, "emoji_name": null,
                });
            }
        });
        let ada = row_of(&app, ADA);
        assert_eq!(
            member_list::row_height(&ada, ListKind::Community),
            height,
            "{status:?}"
        );
        let rows = row_tops(&groups(&app), false);
        let (_, top, _) = rows
            .iter()
            .find(|(id, _, _)| id.0 == ADA)
            .copied()
            .expect("ada's row");
        let placed = placed_in(&app, &Local::default());
        let in_row = |text: &str| -> Vec<Rectangle> {
            find(&placed, text)
                .into_iter()
                .copied()
                .filter(|bounds| bounds.y >= top && bounds.y < top + height)
                .collect()
        };
        let name = in_row(&ada.name);
        let game = in_row("Example Quest");
        if let Some(text) = status {
            // The status's line under the name; no game's line.
            let line = in_row(text);
            assert_eq!(
                (name.len(), line.len(), game.len()),
                (1, 1, 0),
                "{placed:?}"
            );
            assert!((line[0].y - (name[0].y + 20.0)).abs() < 0.01, "{line:?}");
            continue;
        }
        assert_eq!((name.len(), game.len()), (1, 1), "{placed:?}");
        // The game's line under the name, after the 12 px glyph and 4 px.
        assert_eq!(game[0].x, LIST_X + member_list::TEXT_LEFT + 12.0 + 4.0);
        assert!(
            (game[0].y - (name[0].y + 20.0)).abs() < 0.01,
            "{name:?} {game:?}"
        );
        assert!(game[0].height <= 14.0 + 0.01, "{game:?}");
        // No clock and no picture in the row.
        assert!(in_row("30:00").is_empty(), "{placed:?}");
    }
    // A long name is cut with an ellipsis before the row's end.
    let long = "Example Quest: The Extraordinarily Long Anniversary Edition";
    let app = app_with(true, |d| d["activities"][0]["name"] = json!(long));
    let placed = placed_in(&app, &Local::default());
    let cut: Vec<&(String, Rectangle)> = placed
        .iter()
        .filter(|(text, _)| text.starts_with("Example Quest") && text.ends_with('…'))
        .collect();
    assert_eq!(cut.len(), 2, "the card's and the row's: {placed:?}");
    for (_, bounds) in cut {
        assert!(
            bounds.x + bounds.width <= LIST_X + member_list::ROW_WIDTH - 8.0 + 0.5,
            "{bounds:?}"
        );
    }
}

#[test]
fn rows_without_a_game_are_unchanged() {
    // The heights and places of #1413 and before: 40 px, the name at the text's left edge,
    // 10 px under the row's top; nothing reserved for a game.
    let app = nobody_playing();
    let groups = groups(&app);
    let placed = placed_in(&app, &Local::default());
    for (user, top, height) in row_tops(&groups, false) {
        let member = groups
            .iter()
            .flat_map(|group| &group.members)
            .find(|member| member.user_id == user)
            .expect("the member");
        assert_eq!(
            height,
            if member.custom_status.is_some() {
                42.0
            } else {
                40.0
            }
        );
        let name = find(&placed, &member.name);
        assert!(
            name.iter()
                .any(|bounds| bounds.x == LIST_X + member_list::TEXT_LEFT
                    && (bounds.y
                        - (top + height / 2.0
                            - 10.0
                            - if member.custom_status.is_some() {
                                7.0
                            } else {
                                0.0
                            }))
                    .abs()
                        < 0.01),
            "{}: {name:?} at {top}",
            member.name
        );
    }
    // The same rows beside a player: unchanged pixel for pixel, the section aside (they
    // move down by its height: nothing separates it from the first header but the header's
    // own padding, member list ranges spec §5.1).
    let playing = app_with(true, |_| {});
    let section = member_list::activity_height(&self::groups(&playing), false);
    assert_eq!(section, 32.0 + CARD_H);
    assert_eq!(section, 92.0);
    let before = draw_list(&app, &Local::default());
    let after = draw_list(&playing, &Local::default());
    let rows_before = row_tops(&groups, false);
    let charlie = rows_before
        .iter()
        .find(|(id, _, _)| id.0 == CHARLIE)
        .copied()
        .expect("charlie's row");
    let width = headless::SIZE.width as usize;
    let shift = section as usize;
    for y in charlie.1 as usize..(charlie.1 + charlie.2) as usize {
        for x in 0..264 {
            let a = &before[(y * width + x) * 4..(y * width + x) * 4 + 4];
            let b = &after[((y + shift) * width + x) * 4..((y + shift) * width + x) * 4 + 4];
            assert_eq!(a, b, "charlie's row at ({x}, {y})");
        }
    }
}

#[test]
fn list_height_is_what_is_drawn() {
    let make = |count: usize| {
        let list: Vec<Player> = (0..count)
            .map(|i| Player {
                name: ["Ann", "Bob", "Cat", "Dan"][i],
                game: "Example Quest",
                started: Some(60_000 * (i as i64 + 1)),
                // A game each (#1536: one icon is one game, one card).
                icon: Some(i as u64 + 1),
            })
            .collect();
        players(&list, 3)
    };
    for (count, expanded) in [(0, false), (1, false), (3, false), (4, false), (4, true)] {
        let app = make(count);
        let groups = groups(&app);
        let mut local = Local::default();
        local.member_list.set_activity_expanded(expanded);
        let what = format!("{count} players, expanded {expanded}");
        // Every row's name where the bookkeeping puts its row.
        let placed = placed_in(&app, &local);
        let tops = row_tops(&groups, expanded);
        for (user, top, height) in &tops {
            let member = groups
                .iter()
                .flat_map(|group| &group.members)
                .find(|member| member.user_id == *user)
                .expect("the member");
            let name = find(&placed, &member.name);
            let lines = if member.game.is_some() { 34.0 } else { 20.0 };
            let expected = top + 4.0 + (height - 8.0 - lines) / 2.0;
            assert!(
                name.iter().any(|bounds| (bounds.y - expected).abs() < 0.01),
                "{what}: {} at {expected}: {name:?}",
                member.name
            );
        }
        // The list's height: the last slot's end and the list's 8 px padding.
        let (_, top, height) = tops.last().copied().expect("rows");
        assert_eq!(
            member_list::list_height(&groups, ListKind::Community, expanded),
            slot_end(top, height) + 8.0,
            "{what}"
        );
        // The drawn content as tall: the scrollable's content node.
        let mut harness = Harness::sized(iced::Size::new(900.0, 20_000.0));
        let frame = harness.frame(list(&app, &groups, &local));
        let content = deepest_tall_child(frame.node());
        assert_eq!(
            content,
            member_list::list_height(&groups, ListKind::Community, expanded),
            "{what}"
        );
        // The rows near a viewport just above a row's top end with the row before.
        for (index, (_, top, height)) in tops.iter().enumerate() {
            let end = slot_end(*top, *height);
            let at = |offset_y: f32| {
                member_list::visible_rows(
                    &groups,
                    ListKind::Community,
                    MemberViewport {
                        offset_y,
                        height: 0.0,
                    },
                    expanded,
                )
            };
            assert!(at(end - 0.5).contains(&index), "{what}: row {index}");
            assert!(!at(end + 0.5).contains(&index), "{what}: row {index}");
        }
    }
}

/// Every node's bounds in `node`'s tree, in the window's coordinates (a node's bounds are
/// relative to its parent's).
fn absolute_bounds(node: &iced::advanced::layout::Node) -> Vec<Rectangle> {
    fn walk(node: &iced::advanced::layout::Node, origin: iced::Vector, out: &mut Vec<Rectangle>) {
        let bounds = node.bounds() + origin;
        out.push(bounds);
        let origin = iced::Vector::new(bounds.x, bounds.y);
        for child in node.children() {
            walk(child, origin, out);
        }
    }
    let mut out = Vec::new();
    walk(node, iced::Vector::ZERO, &mut out);
    out
}

/// The height of the list's scrolled content in a frame of the list alone, laid out in a
/// window taller than it: the first node down the tree shorter than the window (the list's
/// container and its scrollable fill the window; the content under them is as tall as it is).
fn deepest_tall_child(node: &iced::advanced::layout::Node) -> f32 {
    fn content(node: &iced::advanced::layout::Node, window: f32) -> f32 {
        node.children()
            .iter()
            .map(|child| {
                let height = child.bounds().height;
                if height < window {
                    height
                } else {
                    content(child, window)
                }
            })
            .fold(0.0, f32::max)
    }
    content(node, node.bounds().height)
}

#[test]
fn pictures_only_for_the_cards_near_the_viewport_each_once() {
    // 500 players, each of a game of their own (a game of several players has one card and
    // one picture: `member_list_activity_groups.rs`). The section draws on rows 0–99 (member
    // list ranges spec §5.5): fewer than 100 cards, the first players.
    let list: Vec<Player> = (0..500)
        .map(|i| Player {
            name: "Player",
            game: "Example Quest",
            started: Some(1_000 * (i as i64 + 1)),
            icon: Some(i as u64 + 1),
        })
        .collect();
    let app = players(&list, 0);
    let model = main::model(&app);
    let Some(main::Members::Community(list)) = model.members.clone() else {
        panic!("the community's member list");
    };
    // The fixture's own members take some of those rows.
    let cards = member_list::player_groups(&list.players).len();
    assert!((61..100).contains(&cards), "{cards} cards");
    let mut local = Local::default();
    let icon = |hash: u64| {
        let endpoints = status_popout::endpoints(&app).expect("logged in");
        let icon = GameIcon {
            source: IconSource::Steam,
            hash: IconHash::parse(&format!("{hash:016x}")).expect("hash"),
            cover: None,
        };
        flaxative_core::media_urls::game_icon(endpoints, &icon, ICON_REQUEST).expect("a host")
    };
    // Collapsed: three cards (the most recent starts: players 0, 1, 2), three pictures.
    let wanted = media::game_icons_wanted(&model, &app, &local);
    assert_eq!(wanted, [icon(1), icon(2), icon(3)]);
    // Expanded, at the top: the cards of the first screen and the next, each picture once.
    let _ = main::update(
        &mut local,
        main::Message::MemberListActivityExpanded(true),
        &app,
    );
    let viewport = MemberViewport {
        offset_y: 0.0,
        height: 800.0,
    };
    let _ = main::update(
        &mut local,
        main::Message::MemberListScrolled(viewport),
        &app,
    );
    let range = member_list::visible_player_cards(&list, viewport, true);
    assert_eq!(range.start, 0);
    // Cards reach 1600 px: (1600 - 32) / 68 + 1 = 24 cards.
    assert_eq!(range.len(), 24, "{range:?}");
    let wanted = media::game_icons_wanted(&model, &app, &local);
    let expected: Vec<Url> = (1..=24).map(icon).collect();
    assert_eq!(wanted, expected);
    // Scrolled to card 60: only the cards a screen above to a screen below.
    let viewport = MemberViewport {
        offset_y: card_top(60),
        height: 800.0,
    };
    let _ = main::update(
        &mut local,
        main::Message::MemberListScrolled(viewport),
        &app,
    );
    let range = member_list::visible_player_cards(&list, viewport, true);
    assert!(
        range.contains(&60) && !range.contains(&0) && !range.contains(&(cards - 1)),
        "{range:?}"
    );
    let middle = media::game_icons_wanted(&model, &app, &local);
    assert!(middle.contains(&icon(61)), "{middle:?}");
    assert!(
        !middle.contains(&icon(1)) && !middle.contains(&icon(cards as u64)),
        "{middle:?}"
    );
    assert!(middle.len() <= 37, "{}", middle.len());
    // Asked for through the restricted loader as game icons, each once however often.
    let loader = Arc::new(Loader::default());
    let mut images = Images::new(loader.clone());
    for _ in 0..3 {
        let _ = media::request_game_icons(&mut images, &middle);
    }
    let asked = loader.asked();
    assert_eq!(asked.len(), middle.len());
    assert!(
        asked
            .iter()
            .all(|(url, kind)| *kind == RestrictedKind::GameIcon && middle.contains(url))
    );
    // The cards' avatars are asked for near the viewport too (still).
    let (still, animated) = media::wanted(&model, &app, &local);
    assert!(animated.is_empty());
    let _ = still;
}

#[test]
fn the_clock_ticks_while_a_card_shows_one() {
    // Ada's card has a clock: once a second.
    let app = app_with(true, |_| {});
    assert!(main::member_list::clock_shown(&app));
    assert!(main::ticks_every_second(&app));
    // Without a start: no clock on the card, no timer.
    let app = app_with(true, no_start);
    assert!(!main::member_list::clock_shown(&app));
    assert!(!main::ticks_every_second(&app));
    // Four players, one without a start: the cards with clocks come first, so a collapsed
    // section shows a clock whenever anyone has one.
    let app = four_players();
    assert!(main::member_list::clock_shown(&app));
    let groups = groups(&app);
    let first = member_list::activity_members(&groups)[0];
    assert!(
        first
            .game
            .as_ref()
            .and_then(|game| game.clock.as_ref())
            .is_some()
    );
    // The list closed: no card, no timer.
    let mut closed = app_with(true, |_| {});
    closed.ui.member_list_open = false;
    assert!(!main::ticks_every_second(&closed));
}

#[test]
fn hiding_the_own_game_hides_its_card_and_its_line() {
    let mut app = app_with(true, |_| {});
    app.session.presence_activities = true;
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    let farm = SeenGame {
        key: GameKey::exe("examplefarm.exe").expect("an exe key"),
        name: "Example Farm".to_owned(),
        source: Source::Added,
        pids: vec![7],
        started_ms: None,
    };
    for at in [T0, T0 + 15_000] {
        app.notif_settings.set_clock(Clock::Fixed(ts(at)));
        app.apply(CoreEvent::Games(GamesEvent::Scan {
            at_ms: u64::try_from(at).expect("after 1970"),
            games: vec![farm.clone()],
        }));
    }
    let own = row_of(&app, CHARLIE).game.expect("the own game");
    assert_eq!(own.name, "Example Farm");
    assert_eq!(
        own.icon,
        Some(GameIconSlot::Glyph),
        "an added game: the glyph"
    );
    assert_eq!(member_list::activity_count(&groups(&app)), 2);
    let farm_texts = |app: &App| {
        placed_in(app, &Local::default())
            .into_iter()
            .filter(|(text, _)| text == "Example Farm")
            .count()
    };
    assert_eq!(farm_texts(&app), 2, "the card and the row");
    // "Stop showing games": neither.
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Share(false))),
    );
    assert_eq!(row_of(&app, CHARLIE).game, None);
    assert_eq!(member_list::activity_count(&groups(&app)), 1);
    assert_eq!(farm_texts(&app), 0);
}

#[test]
fn without_game_icons_the_card_draws_the_glyph() {
    // A server without game icons: the icon in the presence is ignored, nothing is asked
    // for, and the card draws the glyph tile.
    let app = app_with(false, with_cover);
    let ada = row_of(&app, ADA);
    let block = ada.game.expect("ada's game");
    assert_eq!(block.icon, None);
    assert_eq!(block.name, "Example Quest");
    let local = Local::default();
    assert!(
        media::game_icons_wanted(&main::model_with(&app, &local.member_list), &app, &local)
            .is_empty()
    );
    assert_eq!(
        game_icon::slot(&app, Some(&quest_icon()), GameIconSize::Card),
        None
    );
    let pixels = draw_list(&app, &local);
    let (x, y) = tile_corner(&groups(&app), ADA);
    let tertiary = rgb(Theme::DARK.colors().background_tertiary);
    close(
        pixel(&pixels, x + 4, y + 4),
        tertiary,
        "the glyph tile's fill",
    );
    let middle = pixel(&pixels, x + 24, y + 24);
    assert!(
        middle[..3]
            .iter()
            .zip(tertiary)
            .any(|(a, e)| a.abs_diff(e) > 8),
        "the glyph in the middle: {middle:?}"
    );
}

#[test]
fn old_server_draws_the_icon_enlarged() {
    // A server whose icon has no cover (before #1523): the 32 px icon drawn at 48 px (asked
    // for at its largest, 64), where the glyph tile was: nothing moved.
    let app = app_with(true, |_| {});
    let url = row_url(&app, &quest_icon());
    assert_eq!(url.query(), Some("size=64"));
    let block = row_of(&app, ADA).game.expect("ada's game");
    assert_eq!(
        block.icon,
        Some(GameIconSlot::Image {
            cover: None,
            icon: url.clone()
        })
    );
    let mut local = Local::default();
    assert_eq!(
        media::game_icons_wanted(&main::model_with(&app, &local.member_list), &app, &local),
        vec![url.clone()]
    );
    let before = draw_list(&app, &local);
    local
        .media
        .images
        .insert(url, LoadedImage::Still(quest_picture()));
    let after = draw_list(&app, &local);
    let (x, y) = tile_corner(&groups(&app), ADA);
    let tertiary = rgb(Theme::DARK.colors().background_tertiary);
    close(
        pixel(&before, x + 4, y + 24),
        tertiary,
        "the glyph while it loads",
    );
    for (dx, dy) in [(4, 4), (43, 4), (4, 43), (43, 43)] {
        close(
            pixel(&after, x + dx, y + dy),
            QUEST_BLUE,
            "the enlarged icon",
        );
    }
    let width = headless::SIZE.width as usize;
    // The software renderer draws the 32 px icon scaled 1.5 times one pixel to the left of
    // its square (lavapipe draws it in place: the goldens); that column is the tile's too.
    for (index, (a, b)) in before.chunks(4).zip(after.chunks(4)).enumerate() {
        let (px, py) = (index % width, index / width);
        if (x - 1..x + TILE).contains(&px) && (y..y + TILE).contains(&py) {
            continue;
        }
        assert_eq!(a, b, "pixel ({px}, {py}) changed outside the tile");
    }
}

#[test]
fn cover_preferred_over_the_icon() {
    let app = app_with(true, with_cover);
    let (cover, icon) = (
        row_cover_url(&app, &quest_with_cover()),
        row_url(&app, &quest_with_cover()),
    );
    assert_eq!(cover.query(), Some("size=128"));
    let mut local = Local::default();
    assert_eq!(
        media::game_icons_wanted(&main::model_with(&app, &local.member_list), &app, &local),
        vec![cover.clone()]
    );
    local
        .media
        .images
        .insert(icon, LoadedImage::Still(quest_picture()));
    local
        .media
        .images
        .insert(cover.clone(), LoadedImage::Still(cover_picture()));
    assert_eq!(
        media::game_icons_wanted(&main::model_with(&app, &local.member_list), &app, &local),
        vec![cover]
    );
    let pixels = draw_list(&app, &local);
    let (x, y) = tile_corner(&groups(&app), ADA);
    let bottom = pixel(&pixels, x + 24, y + 44);
    assert!(
        is_dark_cover_blue(bottom),
        "the cover, not the icon: {bottom:?}"
    );
}

#[test]
fn glyph_tile_has_an_edge_in_dark() {
    let app = app_with(true, |d| {
        d["activities"][0]
            .as_object_mut()
            .expect("an activity")
            .remove("icon");
    });
    let pixels = draw_list(&app, &Local::default());
    let (x, y) = tile_corner(&groups(&app), ADA);
    let fill = pixel(&pixels, x + 4, y + 4);
    let edge = pixel(&pixels, x, y + 24);
    let lighter = |a: [u8; 4], b: [u8; 3]| a[..3].iter().zip(b).all(|(a, b)| *a > b);
    assert!(
        lighter(edge, [fill[0], fill[1], fill[2]]),
        "edge {edge:?}, fill {fill:?}"
    );
}

#[derive(Default)]
struct Loader {
    restricted: Mutex<Vec<(Url, RestrictedKind)>>,
}

impl Loader {
    fn asked(&self) -> Vec<(Url, RestrictedKind)> {
        self.restricted.lock().expect("loads").clone()
    }
}

impl ImageLoader for Loader {
    fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(async { Err(ImageError("not in this test".to_owned())) })
    }

    fn load_restricted(
        &self,
        url: Url,
        kind: RestrictedKind,
    ) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
        self.restricted.lock().expect("loads").push((url, kind));
        Box::pin(async { Err(ImageError("never polled".to_owned())) })
    }
}

#[test]
fn fallback_cover_then_icon_then_glyph() {
    // #1523: while the cover loads, the glyph tile (the icon not asked for); once the cover
    // failed (a 500, waiting for its retry) or was refused, the icon is asked for and drawn;
    // when the icon fails too, the glyph. A retry of the cover that loads shows the cover.
    let now = Arc::new(Mutex::new(Instant::now()));
    let clock = now.clone();
    let loader = Arc::new(Loader::default());
    let mut images = Images::new(loader.clone())
        .with_clock(move || *clock.lock().expect("clock"))
        .with_random(|| 0.0);
    let media_host = Url::parse("https://fluxer.example/media/").expect("url");
    let at = |hash: &str, size: u32| {
        media_host
            .join(&format!("game-icons/steam/{hash}.webp?size={size}"))
            .expect("url")
    };
    let tertiary = rgb(Theme::DARK.colors().background_tertiary);
    let mut harness = Harness::new();
    let mut tile_at = |images: &Images, slot: &GameIconSlot| {
        let frame = harness.frame::<()>(game_icon::tile(
            slot,
            slot.picture(images),
            GameIconSize::Card,
        ));
        let pixels = harness.draw(&frame, Point::ORIGIN, "game_icon_tile");
        (pixel(&pixels, 3, 20), pixel(&pixels, 32, 60))
    };
    let loaded = |images: &Images, url: &Url, picture: image::RgbaImage| ImageMessage::Loaded {
        load_id: images.loading_id(url).expect("load in flight"),
        url: url.clone(),
        result: Ok(Picture::Still(Handle::from_rgba(
            picture.width(),
            picture.height(),
            picture.into_raw(),
        ))),
    };

    for refusal in [
        ImageError("HTTP 500".to_owned()),
        ImageError::refused("over 128 KiB"),
    ] {
        let (cover, icon) = (at(COVER_HASH, 128), at(QUEST_HASH, 64));
        let slot = GameIconSlot::Image {
            cover: Some(cover.clone()),
            icon: icon.clone(),
        };
        images.forget(&cover);
        images.forget(&icon);
        // Loading: only the cover asked for; the glyph tile.
        assert_eq!(slot.wanted(|url| images.state(url)), vec![&cover]);
        let _ = media::request_game_icons(&mut images, std::slice::from_ref(&cover));
        assert_eq!(slot.shown(|url| images.state(url)), None);
        close(tile_at(&images, &slot).0, tertiary, "loading");
        // The cover fails: the icon is wanted too, and drawn once it arrives.
        images.update(ImageMessage::Loaded {
            load_id: images.loading_id(&cover).expect("load in flight"),
            url: cover.clone(),
            result: Err(refusal.clone()),
        });
        assert_eq!(
            slot.wanted(|url| images.state(url)),
            vec![&cover, &icon],
            "{refusal:?}"
        );
        close(
            tile_at(&images, &slot).0,
            tertiary,
            "the icon not there yet",
        );
        let _ = media::request_game_icons(&mut images, std::slice::from_ref(&icon));
        images.update(loaded(&images, &icon, quest_picture()));
        assert_eq!(slot.shown(|url| images.state(url)), Some(&icon));
        let (left, bottom) = tile_at(&images, &slot);
        close(left, QUEST_BLUE, "the icon after the cover failed");
        close(bottom, QUEST_BLUE, "the icon after the cover failed");
        // The icon fails too: the glyph.
        images.forget(&icon);
        let _ = media::request_game_icons(&mut images, std::slice::from_ref(&icon));
        images.update(ImageMessage::Loaded {
            load_id: images.loading_id(&icon).expect("load in flight"),
            url: icon.clone(),
            result: Err(ImageError("HTTP 404".to_owned())),
        });
        assert_eq!(slot.shown(|url| images.state(url)), None);
        close(tile_at(&images, &slot).0, tertiary, "both failed");
    }

    // A failed cover is asked for again once its retry is due, and drawn when it loads.
    let (cover, icon) = (at(COVER_HASH, 128), at(QUEST_HASH, 64));
    let slot = GameIconSlot::Image {
        cover: Some(cover.clone()),
        icon: icon.clone(),
    };
    images.forget(&cover);
    images.forget(&icon);
    let _ = media::request_game_icons(&mut images, std::slice::from_ref(&cover));
    images.update(ImageMessage::Loaded {
        load_id: images.loading_id(&cover).expect("load in flight"),
        url: cover.clone(),
        result: Err(ImageError("HTTP 500".to_owned())),
    });
    let _ = media::request_game_icons(&mut images, std::slice::from_ref(&icon));
    images.update(loaded(&images, &icon, quest_picture()));
    *now.lock().expect("clock") += Duration::from_secs(60);
    let before = loader.asked().len();
    let wanted: Vec<Url> = slot
        .wanted(|url| images.state(url))
        .into_iter()
        .cloned()
        .collect();
    let _ = media::request_game_icons(&mut images, &wanted);
    let asked: Vec<Url> = loader.asked().into_iter().map(|(url, _)| url).collect();
    assert_eq!(
        &asked[before..],
        std::slice::from_ref(&cover),
        "the cover again, not the icon"
    );
    // While the retry loads, the icon stays (nothing flickers back to the glyph).
    close(
        tile_at(&images, &slot).0,
        QUEST_BLUE,
        "the icon during the retry",
    );
    images.update(loaded(&images, &cover, cover_picture()));
    assert_eq!(slot.shown(|url| images.state(url)), Some(&cover));
    assert!(
        is_dark_cover_blue(tile_at(&images, &slot).1),
        "the cover at last"
    );
    // Every load went through the restricted loader as a game icon.
    assert!(
        loader
            .asked()
            .iter()
            .all(|(_, kind)| *kind == RestrictedKind::GameIcon)
    );
}

/// #1523 review, item 1: the screenshots' fixture loader fails a broken cover as the
/// devserver does (a 500), even though its `Images` has no loader, and the screen then asks
/// for the icon, which the tile draws.
#[test]
fn fixture_loader_fails_the_broken_cover_and_draws_the_icon() {
    let app = app_with(true, |d| {
        d["activities"][0]["icon"]["cover"] = json!(common::BROKEN_COVER_HASH);
    });
    let mut local = Local::default();
    common::load_fixture_images(&app, &mut local);
    let slot = row_of(&app, ADA)
        .game
        .and_then(|game| game.icon)
        .expect("a slot");
    let images = &local.media.images;
    let cover = slot.cover().expect("a cover");
    assert!(
        matches!(images.state(cover), ImageState::Failed { .. }),
        "{:?}",
        images.state(cover)
    );
    assert_eq!(slot.shown(|url| images.state(url)), slot.icon());
    let pixels = draw_list(&app, &local);
    let (x, y) = tile_corner(&groups(&app), ADA);
    close(
        pixel(&pixels, x + 3, y + 3),
        QUEST_BLUE,
        "the icon, not the glyph",
    );
}

#[test]
fn restricted_host_only_for_covers() {
    // A cover is built on the account's media host only, whatever the presence says: the
    // hash is the only thing taken from it, and a malformed one is no cover (the icon stays).
    let app = app_with(true, |d| {
        d["activities"][0]["icon"]["cover"] = json!("https://evil.example/x.webp");
    });
    let block = row_of(&app, ADA).game.expect("ada's block");
    let slot = block.icon.expect("a slot");
    assert_eq!(slot.cover(), None, "a malformed cover is dropped");
    assert!(slot.icon().is_some(), "the icon stays");
    let app = app_with(true, with_cover);
    let slot = row_of(&app, ADA)
        .game
        .and_then(|game| game.icon)
        .expect("a slot");
    let endpoints = status_popout::endpoints(&app).expect("logged in");
    let media_host = Url::parse(&endpoints.media).expect("the media endpoint");
    for url in [
        slot.cover().expect("a cover"),
        slot.icon().expect("an icon"),
    ] {
        assert_eq!(url.origin(), media_host.origin(), "{url}");
    }
    let loader = Arc::new(Loader::default());
    let mut images = Images::new(loader.clone());
    let wanted = media::game_icons_wanted(&main::model(&app), &app, &Local::default());
    let _ = media::request_game_icons(&mut images, &wanted);
    assert!(
        loader
            .asked()
            .iter()
            .all(|(_, kind)| *kind == RestrictedKind::GameIcon)
    );
    assert_eq!(loader.asked().len(), 1, "the cover only");
}

#[test]
fn dm_and_friends_rows_keep_the_small_glyph() {
    // #1523 changes only the member list and the profile card: a DM or friends row whose
    // custom status keeps its line still draws today's 16 px controller at its end for a game
    // with a cover, on a server with game icons.
    let app = app_with(true, |d| {
        with_cover(d);
        d["custom_status"] = json!({
            "text": "heads down", "expires_at": null, "emoji_id": null, "emoji_name": null,
        });
    });
    let line = status_popout::row_line(&app, Snowflake(ADA)).expect("ada's row line");
    assert!(
        matches!(line, status_popout::RowLine::Custom { .. }),
        "the custom status keeps the line"
    );
    let icon = status_popout::row_game_icon::<()>(Some(&line), |theme: &Theme| {
        theme.colors().text_tertiary
    })
    .expect("the controller at the row's end");
    let mut harness = Harness::new();
    let frame = harness.frame(iced::widget::container(icon).width(iced::Shrink));
    let bounds = frame.node().bounds();
    assert_eq!((bounds.width, bounds.height), (16.0, 16.0), "{bounds:?}");
}

#[test]
fn debug_names_no_url() {
    // The slot's and the block's `Debug` name no hash and no URL (Global Constraints), the
    // cover's included (#1523 review, item 8).
    let app = app_with(true, with_cover);
    let block = row_of(&app, ADA).game.expect("ada's game block");
    let slot = block.icon.clone().expect("a slot");
    assert!(slot.cover().is_some(), "the presence carries a cover");
    let printed = [
        format!("{block:?}"),
        format!("{block:#?}"),
        format!("{slot:?}"),
        format!("{slot:#?}"),
        format!("{:?}", block.icon),
    ];
    for text in &printed {
        for secret in [
            QUEST_HASH,
            COVER_HASH,
            "game-icons",
            "http",
            "Example Quest",
        ] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
    assert_eq!(format!("{slot:?}"), "Image(cover)");
}
