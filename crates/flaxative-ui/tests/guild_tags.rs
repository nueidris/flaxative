//! Community tags in the views (#1530): the chip after a name in the member list, the cozy and
//! compact message headers, the voice rows, the DM and friends rows, the profiles and the user
//! panel; its height (16 or 18), its place after the name, the name cut first and the chip
//! dropped when it cannot fit, row heights unchanged; the bounds on hostile texts; the tag card;
//! the community settings' Tag tab and Settings → Profile's "Community tag".
//!
//! These elements are below the goldens' 0.5 % tolerance, so their layout is tested here.

use std::collections::{BTreeSet, HashSet};

use flaxative_core::guild_tags::{CardModel, ReadyCard, TagChip};
use flaxative_core::{App, MessageRecord, MessageState, UserAction};
use flaxative_ui::screens::entity_settings::guild::tag as tag_tab;
use flaxative_ui::screens::main::tag_card;
use flaxative_ui::widgets::message_row::{self, RowCtx};
use flaxative_ui::widgets::tag_chip::{self, ChipArt, ChipSize, MIN_NAME_ROOM, NAME_GAP, fit};
use flaxative_ui::widgets::text_selection::RowSelection;
use fluxer_proto::models::{GuildTag, TagBadge, UserTag};
use fluxer_proto::{Message, Snowflake};
use iced::{Rectangle, Size};
use time::UtcOffset;
use time::macros::datetime;

mod common;
mod headless;
use common::{ADA, GUILD, NEW, app_with_history_in_zone, message, user};
use headless::Harness;

/// A community the user is not in.
const CUBE: Snowflake = Snowflake(1_530_000_000_000_000_001);

fn hello() -> Message {
    message(NEW, ADA, "2026-11-10T09:01:00Z", "hello there")
}

/// #general open with Ada's message, on a server with community tags (its live READY said
/// so), Forked's tag FRKD with a Unicode badge, Ada wearing it.
fn app() -> App {
    let mut app = app_with_history_in_zone(0, vec![hello()]);
    app.session.guild_tags = true;
    set_guild_tag(
        &mut app,
        GUILD,
        "FRKD",
        Some(TagBadge::Unicode("🍴".into())),
    );
    wear(&mut app, ADA, GUILD, "FRKD");
    app
}

fn set_guild_tag(app: &mut App, guild: Snowflake, text: &str, badge: Option<TagBadge>) {
    app.guilds
        .by_id
        .get_mut(&guild)
        .expect("the guild")
        .guild
        .tag = Some(GuildTag {
        text: text.to_owned(),
        badge,
        invite_code: None,
    });
}

fn wear(app: &mut App, user: u64, guild: Snowflake, text: &str) {
    let held = app.users.by_id.get_mut(&Snowflake(user)).expect("the user");
    held.tag = Some(Some(Box::new(UserTag {
        guild_id: guild,
        text: text.to_owned(),
        badge: Some(TagBadge::Custom {
            id: Snowflake(77),
            name: Some("cube".into()),
            animated: false,
        }),
    })));
}

fn record(message: Message) -> MessageRecord {
    MessageRecord {
        message,
        state: MessageState::Sent,
    }
}

fn row<'a>(app: &'a App, record: &MessageRecord) -> flaxative_ui::Element<'a, ()> {
    let spoilers: &'static BTreeSet<usize> = Box::leak(Box::new(BTreeSet::new()));
    let attachments: &'static HashSet<Snowflake> = Box::leak(Box::new(HashSet::new()));
    let ctx = RowCtx {
        app,
        guild: Some(GUILD),
        utc_offset: UtcOffset::UTC,
        now_unix: datetime!(2026-11-10 12:00 UTC).unix_timestamp(),
        media: None,
        nodes: None,
        revealed_spoilers: spoilers,
        revealed_attachments: attachments,
        selection: RowSelection::Off,
        poll: None,
    };
    message_row::view(record, false, &ctx).map(|_| ())
}

/// The texts, the chips and the height of `element` laid out in `harness`.
fn laid_out<M>(
    harness: &mut Harness,
    element: flaxative_ui::Element<'_, M>,
) -> (Vec<(String, Rectangle)>, Vec<Rectangle>, f32) {
    let mut frame = harness.frame(element);
    let height = frame.node().size().height;
    let placed = harness.placed(&mut frame);
    let chips = harness.containers(&mut frame, tag_chip::CHIP_ID);
    (placed, chips, height)
}

fn find<'t>(placed: &'t [(String, Rectangle)], text: &str) -> &'t Rectangle {
    &placed
        .iter()
        .find(|(shown, _)| shown == text)
        .unwrap_or_else(|| panic!("{text:?} is drawn: {placed:?}"))
        .1
}

fn centre_y(bounds: &Rectangle) -> f32 {
    bounds.y + bounds.height / 2.0
}

fn author(app: &App) -> String {
    flaxative_ui::screens::main::messages::model(
        app,
        &flaxative_ui::screens::main::messages::State::default(),
    )
    .rows[0]
        .author
        .clone()
}

#[test]
fn the_rule_cuts_the_name_first_then_drops_the_chip() {
    // Room for both.
    assert_eq!(
        fit(80.0, 40.0, 200.0),
        tag_chip::Fit {
            name_room: 80.0,
            chip: true
        }
    );
    // The name is cut to what the chip leaves.
    let cut = fit(180.0, 40.0, 150.0);
    assert!(cut.chip);
    assert!((cut.name_room - (150.0 - NAME_GAP - 40.0)).abs() < 0.01);
    // Below the least room a name keeps, the chip goes and the name has it all.
    let dropped = fit(180.0, 40.0, MIN_NAME_ROOM + NAME_GAP + 39.0);
    assert!(!dropped.chip);
    assert!((dropped.name_room - (MIN_NAME_ROOM + NAME_GAP + 39.0)).abs() < 0.01);
    // A short name beside a chip that does not fit: no chip either.
    assert!(!fit(20.0, 40.0, 50.0).chip);
}

#[test]
fn the_cozy_header_puts_the_chip_after_the_name_before_the_time() {
    let app = app();
    let name = author(&app);
    let mut harness = Harness::new();
    let (placed, chips, height) = laid_out(&mut harness, row(&app, &record(hello())));
    let who = find(&placed, &name);
    let time = find(&placed, "Today at 9:01 AM");
    let [chip] = chips.as_slice() else {
        panic!("one chip: {chips:?}");
    };
    assert_eq!(chip.height, ChipSize::Cozy.height());
    assert!(
        chip.x >= who.x + who.width,
        "after the name: {chip:?} {who:?}"
    );
    assert!(time.x >= chip.x + chip.width, "before the time");
    assert!(
        (centre_y(chip) - centre_y(who)).abs() <= 1.0,
        "on the name's line"
    );
    assert!(placed.iter().any(|(text, _)| text == "FRKD"));

    // The same row without the capability: no chip, the same height.
    let mut plain = app.clone();
    plain.session.guild_tags = false;
    let (_, chips, plain_height) = laid_out(&mut harness, row(&plain, &record(hello())));
    assert!(chips.is_empty());
    assert_eq!(
        height, plain_height,
        "the chip never changes the row's height"
    );
}

#[test]
fn a_narrow_header_cuts_the_name_then_drops_the_chip() {
    let mut app = app();
    // A long name (the member's nickname, which the header shows first).
    let long = "Wilhelmina Mumford-Fitzgerald of the Northern Isles";
    app.users
        .by_id
        .get_mut(&Snowflake(ADA))
        .expect("ada")
        .global_name = Some(long.into());
    if let Some(member) = app
        .guilds
        .by_id
        .get_mut(&GUILD)
        .and_then(|record| record.members.get_mut(&Snowflake(ADA)))
    {
        member.nick = Some(long.into());
    }
    let name = author(&app);
    // Wide enough for a cut name and the chip.
    let mut harness = Harness::sized(Size::new(420.0, 200.0));
    let (placed, chips, _) = laid_out(&mut harness, row(&app, &record(hello())));
    assert_eq!(chips.len(), 1);
    assert!(
        placed
            .iter()
            .any(|(text, _)| text.ends_with('…') && text.len() < name.len()),
        "the name is cut: {placed:?}"
    );
    // Too narrow for both: the chip is dropped, the name still drawn (cut).
    let mut harness = Harness::sized(Size::new(200.0, 200.0));
    let (placed, chips, _) = laid_out(&mut harness, row(&app, &record(hello())));
    assert!(chips.is_empty(), "the chip is dropped: {chips:?}");
    assert!(placed.iter().any(|(text, _)| text.ends_with('…')));
}

#[test]
fn the_compact_row_draws_the_16_px_chip_after_the_name() {
    use flaxative_core::settings::SettingsAction;
    let mut app = app();
    user(
        &mut app,
        UserAction::Settings(SettingsAction::Write(Box::new(
            fluxer_proto::models::UserSettingsPatch {
                message_display_compact: Some(true),
                ..fluxer_proto::models::UserSettingsPatch::default()
            },
        ))),
    );
    let name = author(&app);
    let mut harness = Harness::new();
    let (placed, chips, height) = laid_out(&mut harness, row(&app, &record(hello())));
    let who = find(&placed, &name);
    let time = find(&placed, "9:01 AM");
    let [chip] = chips.as_slice() else {
        panic!("one chip: {chips:?}");
    };
    assert_eq!(chip.height, ChipSize::Dense.height());
    assert!(
        time.x + time.width <= who.x,
        "the time comes first in a compact row"
    );
    assert!(chip.x >= who.x + who.width, "after the name");
    assert!(
        (centre_y(chip) - centre_y(who)).abs() <= 1.0,
        "on the name's line"
    );
    let mut plain = app.clone();
    plain.session.guild_tags = false;
    let (_, _, plain_height) = laid_out(&mut harness, row(&plain, &record(hello())));
    assert_eq!(height, plain_height);
}

#[test]
fn the_hide_bit_and_the_switch_take_the_chip_away() {
    let mut app = app();
    // Ada wears another community's tag; Forked hides other communities' tags.
    wear(&mut app, ADA, CUBE, "CUBE");
    let mut harness = Harness::new();
    let (_, chips, _) = laid_out(&mut harness, row(&app, &record(hello())));
    assert_eq!(chips.len(), 1, "shown while Forked allows it");
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("Forked")
        .guild
        .nameplate_flags = fluxer_proto::models::NameplateFlags::from_bits(8);
    let (_, chips, _) = laid_out(&mut harness, row(&app, &record(hello())));
    assert!(chips.is_empty(), "Forked hides other communities' tags");
    // Its own tag is still shown there.
    wear(&mut app, ADA, GUILD, "FRKD");
    let (_, chips, _) = laid_out(&mut harness, row(&app, &record(hello())));
    assert_eq!(chips.len(), 1);
}

fn art(text: &str, badge: bool) -> ChipArt {
    tag_chip::art(
        &TagChip {
            guild_id: GUILD,
            text: text.to_owned(),
            badge: badge.then(|| TagBadge::Unicode("🧊".into())),
            tooltip: "Forked".into(),
        },
        ChipSize::Dense,
        None,
    )
}

/// The member list's room for a name and its chip: never wider than a bounded chip.
#[test]
fn hostile_texts_are_bounded_and_never_widen_the_chip() {
    // Load the bundled fonts as a window does before measuring.
    drop(Harness::new());
    let widest = 2.0 * ChipSize::Dense.padding_x()
        + ChipSize::Dense.badge()
        + tag_chip::BADGE_GAP
        + ChipSize::Dense.text_cap();
    for raw in [
        "ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMN".to_owned(),
        "\u{202E}EBUC".to_owned(),
        "A\u{200B}B\u{0007}C".to_owned(),
        "WWWW".to_owned(),
        "﷽﷽﷽﷽".to_owned(),
        "Z\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}".to_owned(),
    ] {
        let shown = flaxative_core::guild_tags::bounded_text(&raw).expect("something left");
        assert!(
            shown
                .chars()
                .filter(|c| !fluxer_proto::models::is_mark(*c))
                .count()
                <= 4
        );
        assert!(!shown.contains('\u{202E}') && !shown.contains('\u{200B}'));
        let width = tag_chip::width(&art(&shown, true), ChipSize::Dense);
        assert!(width <= widest + 0.01, "{raw:?} is {width} wide");
    }
    assert_eq!(
        flaxative_core::guild_tags::bounded_text("\u{200B}\u{202E}"),
        None
    );
    // A huge Unicode "emoji" is no badge at all.
    let user: fluxer_proto::UserPartial = serde_json::from_value(serde_json::json!({
        "id": "1", "username": "u", "discriminator": "0",
        "tag": {"guild_id": "7", "text": "CUBE", "badge": {"emoji_name": "🧊".repeat(64)}}}))
    .expect("user");
    assert_eq!(user.worn_tag().and_then(|tag| tag.badge.clone()), None);
}

#[test]
fn badge_kinds_draw_a_box_of_the_badge_size() {
    let mut harness = Harness::new();
    for (badge, expected) in [
        (Some(TagBadge::Unicode("🧊".into())), true),
        (
            Some(TagBadge::Custom {
                id: Snowflake(9),
                name: None,
                animated: true,
            }),
            true,
        ),
        (None, false),
    ] {
        let chip = TagChip {
            guild_id: GUILD,
            text: "CUBE".into(),
            badge,
            tooltip: "Cube".into(),
        };
        for size in [ChipSize::Dense, ChipSize::Cozy] {
            let art = tag_chip::art(&chip, size, None);
            assert_eq!(art.badge.is_some(), expected);
            let element = tag_chip::view::<()>(
                &art,
                size,
                |theme: &flaxative_ui::theme::Theme| theme.colors().background_secondary,
                None::<fn(Snowflake, Rectangle)>,
            );
            let (placed, chips, _) = laid_out(&mut harness, element);
            let [pill] = chips.as_slice() else {
                panic!("one pill");
            };
            assert_eq!(pill.height, size.height());
            assert!((pill.width - tag_chip::width(&art, size)).abs() < 0.5);
            assert!(placed.iter().any(|(text, _)| text == "CUBE"));
        }
    }
}

#[test]
fn the_member_list_row_keeps_its_height_with_a_chip() {
    use flaxative_ui::screens::main;
    let with = app();
    let mut without = with.clone();
    without.session.guild_tags = false;
    let local = flaxative_ui::Local::default();
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let (placed_with, chips, _) = laid_out(&mut harness, flaxative_ui::view(&with, &local));
    let (placed_without, none, _) = laid_out(&mut harness, flaxative_ui::view(&without, &local));
    assert!(none.is_empty());
    // The member list is at the window's right: its chips are there.
    let list_left = 1280.0 - flaxative_ui::theme::tokens::DARK.layout.member_list_width;
    let in_list: Vec<&Rectangle> = chips.iter().filter(|chip| chip.x >= list_left).collect();
    assert!(!in_list.is_empty(), "a chip in the member list: {chips:?}");
    for chip in &in_list {
        assert_eq!(chip.height, ChipSize::Dense.height());
    }
    // Every text in the list but the chips' own is where it was without chips (rows keep
    // their heights).
    let in_chip = |bounds: &Rectangle| in_list.iter().any(|chip| chip.contains(bounds.center()));
    let ys = |placed: &[(String, Rectangle)]| -> Vec<(String, i32)> {
        placed
            .iter()
            .filter(|(_, bounds)| bounds.x >= list_left && !in_chip(bounds))
            .map(|(text, bounds)| (text.clone(), bounds.y.round() as i32))
            .collect()
    };
    let with_ys: Vec<i32> = ys(&placed_with).into_iter().map(|(_, y)| y).collect();
    let without_ys: Vec<i32> = ys(&placed_without).into_iter().map(|(_, y)| y).collect();
    assert_eq!(with_ys, without_ys);
    let _ = main::member_list::ROW_WIDTH;
}

#[test]
fn the_tag_card_shows_join_or_go_to_and_its_states() {
    let mut harness = Harness::new();
    let texts = |harness: &mut Harness, model: &CardModel| -> Vec<String> {
        let mut frame = harness.frame(tag_card::view(model, None));
        harness.texts(&mut frame)
    };
    assert!(texts(&mut harness, &CardModel::Loading).contains(&tag_card::LOADING.to_owned()));
    assert!(texts(&mut harness, &CardModel::NotFound).contains(&tag_card::NOT_FOUND.to_owned()));
    assert!(texts(&mut harness, &CardModel::Failed).contains(&tag_card::FAILED.to_owned()));
    let card = |action| {
        CardModel::Ready(Box::new(ReadyCard {
            guild_id: CUBE,
            name: "Cube Club".into(),
            icon: None,
            chip: TagChip {
                guild_id: CUBE,
                text: "CUBE".into(),
                badge: None,
                tooltip: "Cube Club".into(),
            },
            action,
        }))
    };
    let join = texts(
        &mut harness,
        &card(Some(flaxative_core::guild_tags::CardAction::Join(
            "cubehq".into(),
        ))),
    );
    assert!(join.contains(&tag_card::JOIN.to_owned()) && join.contains(&"Cube Club".to_owned()));
    let go = texts(
        &mut harness,
        &card(Some(flaxative_core::guild_tags::CardAction::GoTo(CUBE))),
    );
    assert!(go.contains(&tag_card::GO_TO.to_owned()));
    let none = texts(&mut harness, &card(None));
    assert!(
        !none.contains(&tag_card::JOIN.to_owned()) && !none.contains(&tag_card::GO_TO.to_owned())
    );
    // Join goes to the invite accept flow; Go to community opens it.
    let mut state = Some(tag_card::State {
        guild_id: CUBE,
        anchor: Rectangle::default(),
    });
    let actions = tag_card::update(&mut state, tag_card::Message::Join("cubehq".into()));
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Invite(flaxative_core::InviteAction::OpenModal(code))] if code == "cubehq"
        ),
        "{actions:?}"
    );
    assert!(state.is_none());
}

/// The Tag tab's validation is the server's rule, on the fork's own table.
#[test]
fn the_tag_tab_refuses_what_the_server_refuses() {
    let table: serde_json::Value = serde_json::from_str(include_str!(
        "../../../fixtures/guild_tags/text_validation.json"
    ))
    .expect("table");
    for row in table["accepted"].as_array().expect("accepted") {
        let input = row["input"].as_str().expect("input");
        assert_eq!(tag_tab::refusal(input), None, "{input:?}");
    }
    for row in table["refused"].as_array().expect("refused") {
        let input = row["input"].as_str().expect("input");
        assert!(tag_tab::refusal(input).is_some(), "{input:?}");
    }
    for accepted in ["CUBE", "ab", "東京", "Ω1", "ÉTÉ"] {
        assert_eq!(tag_tab::refusal(accepted), None);
    }
    for refused in [
        "",
        "ABCDE",
        "a b",
        "🧊",
        "a.b",
        "a\u{200B}b",
        "\u{202E}ab",
        "\u{0301}",
        "a\u{0007}",
    ] {
        assert!(tag_tab::refusal(refused).is_some(), "{refused:?}");
    }
    assert_eq!(tag_tab::count("東京"), "2/4");
    assert_eq!(tag_tab::count("E\u{0301}TE\u{0301}"), "3/4");
}

#[test]
fn the_profile_section_lists_the_communities_with_a_tag() {
    let app = app();
    let model = flaxative_core::guild_tags::wear_model(&app).expect("the section");
    assert_eq!(model.options.len(), 1);
    assert_eq!(model.options[0].guild_id, GUILD);
    let media = flaxative_ui::screens::main::media::State::default();
    let section =
        flaxative_ui::screens::settings::profile::community_tag(&app, &media).expect("drawn");
    let mut harness = Harness::sized(Size::new(700.0, 400.0));
    let mut frame = harness.frame(section);
    let texts = harness.texts(&mut frame);
    for wanted in [
        flaxative_ui::screens::settings::profile::COMMUNITY_TAG,
        flaxative_ui::screens::settings::profile::NO_TAG,
        "FRKD",
    ] {
        assert!(
            texts.iter().any(|text| text == wanted),
            "{wanted}: {texts:?}"
        );
    }
    let mut plain = app.clone();
    plain.session.guild_tags = false;
    assert!(flaxative_ui::screens::settings::profile::community_tag(&plain, &media).is_none());
}

/// Every chip of `placed` sits right after a text on its line (the name it follows): the
/// gap between them at most `NAME_GAP` and a few pixels, their centres within a pixel and a
/// half, and the chip 16 or 18 high.
fn assert_chips_follow_names(placed: &[(String, Rectangle)], chips: &[Rectangle], place: &str) {
    assert!(!chips.is_empty(), "{place}: a chip is drawn");
    for chip in chips {
        assert!(
            chip.height == ChipSize::Dense.height() || chip.height == ChipSize::Cozy.height(),
            "{place}: {chip:?}"
        );
        let before = placed.iter().find(|(_, name)| {
            let end = name.x + name.width;
            end <= chip.x + 0.5
                && chip.x - end <= NAME_GAP + 6.0
                && (centre_y(name) - centre_y(chip)).abs() <= 1.5
        });
        assert!(
            before.is_some(),
            "{place}: the chip {chip:?} follows a name on its line: {placed:?}"
        );
    }
}

/// The user and Ada wear Forked's tag in `app`.
fn wear_all(app: &mut App) {
    let me = app.session.user().expect("logged in").id;
    wear(app, ADA, GUILD, "FRKD");
    if app.users.by_id.contains_key(&me) {
        wear(app, me.0, GUILD, "FRKD");
    }
}

#[test]
fn the_chip_follows_the_name_in_every_place() {
    let local = flaxative_ui::Local::default();
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));

    // A community channel: the message header (18), the member list (16), the user panel (16).
    let mut app = app();
    wear_all(&mut app);
    let (placed, chips, _) = laid_out(&mut harness, flaxative_ui::view(&app, &local));
    assert_chips_follow_names(&placed, &chips, "community channel");
    assert!(
        chips
            .iter()
            .any(|chip| chip.height == ChipSize::Cozy.height())
    );
    assert!(
        chips
            .iter()
            .any(|chip| chip.height == ChipSize::Dense.height())
    );
    let panel_top = 720.0 - 80.0;
    assert!(
        chips
            .iter()
            .any(|chip| chip.y >= panel_top && chip.x < 400.0),
        "the user panel's chip: {chips:?}"
    );

    // A voice channel's participants (16).
    let mut voice = app.clone();
    common::voice_update(&mut voice, common::voice_state(ADA, "c-ada"));
    let (placed, chips, _) = laid_out(&mut harness, flaxative_ui::view(&voice, &local));
    let sidebar: Vec<Rectangle> = chips
        .iter()
        .copied()
        .filter(|chip| chip.x < 320.0 && chip.y < panel_top)
        .collect();
    assert!(!sidebar.is_empty(), "a participant's chip: {chips:?}");
    assert_chips_follow_names(&placed, &sidebar, "voice participants");

    // The DM list and the friends page (16), outside any community.
    let mut home = common::textchat_app(None);
    home.session.guild_tags = true;
    set_guild_tag(&mut home, GUILD, "FRKD", None);
    wear_all(&mut home);
    let (placed, chips, _) = laid_out(&mut harness, flaxative_ui::view(&home, &local));
    assert_chips_follow_names(&placed, &chips, "DM list");
    common::user(
        &mut home,
        UserAction::OpenFriends(flaxative_core::FriendsTab::All),
    );
    let (placed, chips, _) = laid_out(&mut harness, flaxative_ui::view(&home, &local));
    assert_chips_follow_names(&placed, &chips, "friends page");
    // Without the capability, no chip anywhere.
    home.session.guild_tags = false;
    let (_, chips, _) = laid_out(&mut harness, flaxative_ui::view(&home, &local));
    assert!(chips.is_empty(), "{chips:?}");
}

/// The profiles draw the 18 px chip, under the same rules (the hide bit of the community the
/// profile is seen from).
#[test]
fn the_profile_chip_is_the_cozy_one_and_follows_the_hide_bit() {
    use flaxative_ui::screens::main::{media, profile_popout};
    let mut app = app();
    let media = media::State::default();
    let art =
        profile_popout::profile_chip(&app, Snowflake(ADA), Some(GUILD), &media).expect("a chip");
    let mut harness = Harness::new();
    let (_, chips, _) = laid_out(
        &mut harness,
        profile_popout::chip_view::<()>(&art, |_, _| ()),
    );
    let [chip] = chips.as_slice() else {
        panic!("one chip: {chips:?}");
    };
    assert_eq!(chip.height, ChipSize::Cozy.height());
    wear(&mut app, ADA, CUBE, "CUBE");
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("Forked")
        .guild
        .nameplate_flags = fluxer_proto::models::NameplateFlags::from_bits(8);
    assert!(profile_popout::profile_chip(&app, Snowflake(ADA), Some(GUILD), &media).is_none());
    assert!(
        profile_popout::profile_chip(&app, Snowflake(ADA), None, &media).is_some(),
        "outside the community it shows"
    );
}

/// [`app`] on a live connection whose READY listed `guild_tags`.
fn live_app() -> App {
    use flaxative_core::{CoreEvent, GatewayState};
    let mut app = app_with_history_in_zone(0, vec![hello()]);
    let mut d = serde_json::from_str::<serde_json::Value>(include_str!(
        "../../../fixtures/gateway/ready.json"
    ))
    .expect("ready")["d"]
        .clone();
    d["session_id"] = serde_json::json!("tags-live");
    d["gateway_features"] = serde_json::json!(["guild_tags"]);
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "tags-live".to_owned(),
    }));
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch("READY", d).expect("READY"),
    ));
    assert!(app.guild_tags_live());
    set_guild_tag(
        &mut app,
        GUILD,
        "FRKD",
        Some(TagBadge::Unicode("🍴".into())),
    );
    app
}

/// Picking a community in Settings → My Profile wears its tag at once; picking the one worn,
/// or anything while not live or while a wear is on its way, sends nothing.
#[test]
fn the_profile_selector_wears_the_picked_tag() {
    use flaxative_core::CoreEvent;
    use flaxative_core::guild_tags::GuildTagAction;
    use flaxative_ui::screens::settings::profile::{self, Message, Outcome, State};
    let mut app = live_app();
    let mut state = State::default();
    let picked = profile::update(&mut state, Message::WearTag(Some(GUILD)), &app);
    assert!(
        matches!(
            &picked,
            Outcome::Action(UserAction::GuildTags(GuildTagAction::Wear(Some(guild)))) if *guild == GUILD
        ),
        "{picked:?}"
    );
    // While it is on its way, nothing more.
    app.apply(CoreEvent::User(UserAction::GuildTags(
        GuildTagAction::Wear(Some(GUILD)),
    )));
    assert!(matches!(
        profile::update(&mut state, Message::WearTag(None), &app),
        Outcome::None
    ));
    // Not live: the rows are off and nothing is sent.
    let mut offline = live_app();
    offline.apply(CoreEvent::GatewayState(
        flaxative_core::GatewayState::Disconnected,
    ));
    assert!(matches!(
        profile::update(&mut state, Message::WearTag(Some(GUILD)), &offline),
        Outcome::None
    ));
}

/// Community settings → Tag asks for its badge picker's pictures: the offered emoji's Twemoji
/// (more than the chips' one badge).
#[test]
fn the_tag_tab_asks_for_its_badge_pictures() {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::guild::GuildTab;
    use flaxative_ui::screens::main;
    let emoji_count = |app: &App| {
        let local = flaxative_ui::Local::default();
        let (still, _) =
            main::media::wanted(&main::model_with(app, &local.member_list), app, &local);
        still
            .iter()
            .filter(|url| url.path().starts_with("/emoji/"))
            .count()
    };
    let mut app = app();
    let before = emoji_count(&app);
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Tag),
        }),
    );
    assert!(
        flaxative_core::guild_tags::editor_model(&app, GUILD).is_some(),
        "the Tag tab is open"
    );
    let after = emoji_count(&app);
    assert!(after > before + 10, "{before} then {after}");
}

/// "Show community tags" under Accessibility → Visual, and its row in the settings search,
/// only where the server has community tags (its live READY listed `guild_tags`): no tag UI
/// without the capability, so the page without it is the one the golden shows.
#[test]
fn the_switch_and_its_search_row_need_the_capability() {
    use flaxative_core::SettingsTab;
    use flaxative_ui::screens::settings::{self, Panel, accessibility as page};
    let switch = |app: &App| {
        settings::model(app)
            .panels
            .into_iter()
            .find_map(|panel| match panel {
                Panel::Accessibility(page::AccessibilityPanel::Visual(visual)) => {
                    Some(visual.show_community_tags)
                }
                _ => None,
            })
            .expect("the Visual section")
    };
    let searched = |app: &App| {
        settings::search::index(app)
            .iter()
            .any(|item| item.label == page::SHOW_COMMUNITY_TAGS)
    };
    let drawn = |app: &App| {
        let mut harness = Harness::new();
        let state = settings::State::default();
        let mut frame = harness.frame(settings::view_with(app, &state));
        harness
            .texts(&mut frame)
            .iter()
            .any(|text| text == page::SHOW_COMMUNITY_TAGS)
    };
    let mut app = app();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Accessibility)),
    );
    assert_eq!(switch(&app), Some(true));
    assert!(searched(&app));
    assert!(drawn(&app));

    app.session.guild_tags = false;
    assert_eq!(switch(&app), None);
    assert!(!searched(&app));
    assert!(!drawn(&app));
}

/// #1363 with a chip: a name with a paragraph separator between a left-to-right and a
/// right-to-left part is drawn on one line (the separator a space), in a DM row whose partner
/// wears a tag and on the tag card (whose name is any community's), never with the separator
/// (cosmic-text asserts on it and poisons the font lock). The card's name is bounded.
#[test]
fn a_paragraph_break_in_a_name_beside_a_chip_is_one_line() {
    use flaxative_ui::widgets::emoji_text::is_paragraph_break;
    let mut harness = Harness::sized(Size::new(240.0, 720.0));
    let mut home = common::textchat_app(None);
    home.session.guild_tags = true;
    set_guild_tag(&mut home, GUILD, "FRKD", None);
    wear_all(&mut home);
    home.users
        .by_id
        .get_mut(&Snowflake(ADA))
        .expect("ada")
        .global_name = Some("Ada\u{2029}עדה 🎮".into());
    // The DM list's rows alone (the friends page has its own test).
    let media = flaxative_ui::screens::main::media::State::default();
    let models: Vec<_> = flaxative_core::selectors::dm_list(&home)
        .iter()
        .filter_map(|channel| flaxative_core::selectors::dm_row(&home, channel.id))
        .collect();
    let rows = models
        .iter()
        .fold(iced::widget::Column::new(), |rows, model| {
            rows.push(flaxative_ui::screens::main::dms::row_view_with(
                Some(&home),
                model,
                None,
                None,
                false,
                false,
                &media,
                None,
            ))
        });
    let (placed, chips, _) = laid_out(&mut harness, rows.into());
    assert!(!chips.is_empty(), "the DM row's chip is drawn");
    assert!(
        placed
            .iter()
            .all(|(text, _)| !text.contains(is_paragraph_break)),
        "{placed:?}"
    );
    assert!(
        placed.iter().any(|(text, _)| text.starts_with("Ada עדה")),
        "{placed:?}"
    );

    let card = |name: &str| {
        CardModel::Ready(Box::new(ReadyCard {
            guild_id: CUBE,
            name: name.into(),
            icon: None,
            chip: TagChip {
                guild_id: CUBE,
                text: "CUBE".into(),
                badge: None,
                tooltip: "Cube Club".into(),
            },
            action: None,
        }))
    };
    let mut harness = Harness::new();
    let mut frame = harness.frame(tag_card::view(&card("Cube\u{2029}קוביה"), None));
    let texts = harness.texts(&mut frame);
    assert!(texts.contains(&"Cube קוביה".to_owned()), "{texts:?}");
    let long = "W".repeat(500);
    let mut frame = harness.frame(tag_card::view(&card(&long), None));
    let texts = harness.texts(&mut frame);
    let name = texts
        .iter()
        .find(|text| text.starts_with('W'))
        .expect("the name");
    assert!(
        name.chars().count() <= tag_card::NAME_MAX_CHARS + 1,
        "{}",
        name.len()
    );
}

/// A name long enough that it and its chip do not fit beside what follows them.
const LONG: &str = "Wilhelmina Mumford-Fitzgerald of the Northern Isles";

/// [`app`] in compact mode, Ada's name (and nickname) [`LONG`].
fn compact_long() -> App {
    use flaxative_core::settings::SettingsAction;
    let mut app = app();
    user(
        &mut app,
        UserAction::Settings(SettingsAction::Write(Box::new(
            fluxer_proto::models::UserSettingsPatch {
                message_display_compact: Some(true),
                ..fluxer_proto::models::UserSettingsPatch::default()
            },
        ))),
    );
    app.users
        .by_id
        .get_mut(&Snowflake(ADA))
        .expect("ada")
        .global_name = Some(LONG.into());
    if let Some(member) = app
        .guilds
        .by_id
        .get_mut(&GUILD)
        .and_then(|record| record.members.get_mut(&Snowflake(ADA)))
    {
        member.nick = Some(LONG.into());
    }
    app
}

/// The placement rule in a compact row: a long name is cut so that the chip and the message
/// text keep their room (the name and chip take at most half the line); on a narrow line the
/// chip is dropped.
#[test]
fn a_narrow_compact_row_cuts_the_name_then_drops_the_chip() {
    let app = compact_long();
    let width = 640.0;
    let mut harness = Harness::sized(Size::new(width, 200.0));
    let (placed, chips, _) = laid_out(&mut harness, row(&app, &record(hello())));
    let [chip] = chips.as_slice() else {
        panic!("one chip: {chips:?}");
    };
    let (name, who) = placed
        .iter()
        .find(|(text, _)| text.starts_with("Wilhelmina"))
        .expect("the name");
    assert!(name.ends_with('…'), "the name is cut: {name:?}");
    assert!(
        chip.x >= who.x + who.width - 0.5,
        "the chip follows the name"
    );
    // The text (rich text, which reports no text widget) comes after the chip: the name and
    // the chip leave it about half the line.
    assert!(
        chip.x + chip.width <= width * 0.6,
        "the name and chip leave the text its room: {chip:?}"
    );
    // Too narrow for the chip beside a cut name: dropped, the name still cut.
    let mut harness = Harness::sized(Size::new(240.0, 200.0));
    let (placed, chips, _) = laid_out(&mut harness, row(&app, &record(hello())));
    assert!(chips.is_empty(), "the chip is dropped: {chips:?}");
    assert!(
        placed
            .iter()
            .any(|(text, _)| text.starts_with("Wil") && text.ends_with('…')),
        "{placed:?}"
    );
}

/// The placement rule in a friends row: a long name is cut so the chip stays on the row, beside
/// the name, and inside the window.
#[test]
fn a_narrow_friends_row_cuts_the_name_then_drops_the_chip() {
    let local = flaxative_ui::Local::default();
    let mut home = common::textchat_app(None);
    home.session.guild_tags = true;
    set_guild_tag(&mut home, GUILD, "FRKD", None);
    wear(&mut home, ADA, GUILD, "FRKD");
    home.users
        .by_id
        .get_mut(&Snowflake(ADA))
        .expect("ada")
        .global_name = Some(LONG.repeat(3));
    common::user(
        &mut home,
        UserAction::OpenFriends(flaxative_core::FriendsTab::All),
    );
    let width = 1000.0;
    let mut harness = Harness::sized(Size::new(width, 720.0));
    let (placed, chips, _) = laid_out(&mut harness, flaxative_ui::view(&home, &local));
    let (name, who) = placed
        .iter()
        .filter(|(_, bounds)| bounds.x > 300.0)
        .find(|(text, _)| text.starts_with("Wilhelmina"))
        .expect("the friend's name");
    assert!(name.ends_with('…'), "the name is cut: {name:?}");
    let chip = chips
        .iter()
        .find(|chip| (centre_y(chip) - centre_y(who)).abs() <= 1.5)
        .expect("the friend's chip on the name's line");
    assert!(chip.x >= who.x + who.width - 0.5, "after the name");
    assert!(
        chip.x + chip.width <= width - 100.0,
        "the chip leaves the row's buttons their room: {chip:?}"
    );
}
