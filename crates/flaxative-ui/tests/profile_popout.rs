//! The profile popout on the main screen: where it goes, what a click asks of the store,
//! what it closes on, and which images it wants (the banner, animated per the GIF setting;
//! the avatar, always animated).

use flaxative_core::selectors::profile;
use flaxative_core::{ApiResult, App, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, media, profile_popout};
use flaxative_ui::widgets::popout::{OFFSET, padding, place};
use fluxer_proto::{Snowflake, UserProfileResponse};
use iced::{Point, Rectangle, Size};
use url::Url;

/// `UserAction` has no `PartialEq`: actions are compared as they print.
macro_rules! assert_actions {
    ($actual:expr, $expected:expr $(,)?) => {
        assert_eq!(format!("{:?}", $actual), format!("{:?}", $expected))
    };
}

mod common;
mod headless;
use common::{ADA, GUILD, app_with_history, dispatch};

const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");
const CHARLIE_PROFILE: &str = include_str!("../../../fixtures/rest/user_profile_charlie.json");
const WINDOW: Size = Size::new(1280.0, 720.0);

fn app() -> App {
    let mut app = app_with_history(Vec::new());
    app.apply(CoreEvent::Gateway(dispatch(MEMBER_LIST)));
    app
}

fn open(app: &mut App, local: &mut Local, user: u64, bounds: Rectangle) {
    let actions = main::update(
        local,
        main::Message::OpenProfile {
            user_id: Snowflake(user),
            guild_id: Some(GUILD),
            bounds,
        },
        app,
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

fn answer(app: &mut App, user: u64, fixture: &str) {
    let profile: UserProfileResponse = serde_json::from_str(fixture).expect("profile fixture");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(user),
        guild_id: Some(GUILD),
        profile: Box::new(profile),
    }));
}

#[test]
fn it_opens_right_of_the_target_and_flips_left_at_the_edge() {
    let pad = padding(WINDOW);
    assert_eq!(pad, 8.0);
    let size = Size::new(profile_popout::WIDTH, 400.0);
    // A message author on the left: right-start, 8 px away, top-aligned.
    let author = Rectangle::new(Point::new(400.0, 200.0), Size::new(40.0, 40.0));
    assert_eq!(
        place(author, size, WINDOW),
        Point::new(440.0 + OFFSET, 200.0)
    );
    // A member list row at the right edge: left-start.
    let member = Rectangle::new(Point::new(1024.0, 300.0), Size::new(248.0, 40.0));
    assert_eq!(
        place(member, size, WINDOW),
        Point::new(1024.0 - OFFSET - profile_popout::WIDTH, 300.0)
    );
    // Near the bottom it is shifted up to stay inside the padding.
    let low = Rectangle::new(Point::new(400.0, 700.0), Size::new(40.0, 20.0));
    assert_eq!(place(low, size, WINDOW).y, 720.0 - pad - 400.0);
    // Taller than the window: pinned to the top padding.
    let tall = Size::new(profile_popout::WIDTH, 900.0);
    assert_eq!(place(author, tall, WINDOW).y, pad);
}

#[test]
fn cold_profile_paints_gateway_membership_then_fills_in_the_profile() {
    let mut app = app();
    let mut local = Local::default();
    open(
        &mut app,
        &mut local,
        ADA,
        Rectangle::new(Point::ORIGIN, Size::new(248.0, 40.0)),
    );
    let model = profile::popout(&app).unwrap();
    assert_eq!(model.load, profile::ProfileLoad::Loading);
    let profile::MemberSince::Guild { joined, .. } = &model.member_since else {
        panic!("expected a hydrated guild member");
    };
    assert!(model.bio.is_none());
    let cold = card_texts(&app, &local);
    assert!(cold.contains(&model.display_name));
    assert!(cold.contains(joined));
    assert!(cold.iter().any(|line| line == "Loading profile…"));

    answer(&mut app, ADA, PROFILE);
    let warm = profile::popout(&app).unwrap();
    assert_eq!(warm.load, profile::ProfileLoad::Loaded);
    assert!(warm.bio.is_some());
    let texts = card_texts(&app, &local);
    assert!(texts.iter().all(|line| line != "Loading profile…"));
}

fn card_texts(app: &App, local: &Local) -> Vec<String> {
    let model = profile::popout(app).unwrap();
    let mut harness = headless::Harness::new();
    let mut frame = harness.frame(profile_popout::card(&model, app, &local.media));
    harness.texts(&mut frame)
}

#[test]
fn late_guild_answer_does_not_fill_a_global_card_for_the_same_user() {
    let mut app = app();
    let mut local = Local::default();
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(248.0, 40.0));
    open(&mut app, &mut local, ADA, bounds);
    for action in main::update(
        &mut local,
        main::Message::OpenProfile {
            user_id: Snowflake(ADA),
            guild_id: None,
            bounds,
        },
        &app,
    ) {
        app.apply(CoreEvent::User(action));
    }
    answer(&mut app, ADA, PROFILE);
    let model = profile::popout(&app).unwrap();
    assert_eq!(model.guild_id, None);
    assert_eq!(model.load, profile::ProfileLoad::Loading);
    assert!(model.bio.is_none());
    assert!(model.roles.is_empty());
    let texts = card_texts(&app, &local);
    assert!(texts.iter().any(|line| line == "Loading profile…"));
    assert!(texts.iter().all(|line| line != "Member since"));
}

#[test]
fn switching_profile_ignores_a_late_answer_for_the_previous_user() {
    let mut app = app();
    let mut local = Local::default();
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(248.0, 40.0));
    open(&mut app, &mut local, ADA, bounds);
    open(&mut app, &mut local, common::CHARLIE, bounds);
    let current = |app: &App| profile::popout(app).unwrap().user_id;
    assert_eq!(current(&app), Snowflake(common::CHARLIE));
    answer(&mut app, ADA, PROFILE);
    assert_eq!(current(&app), Snowflake(common::CHARLIE));
    answer(&mut app, common::CHARLIE, CHARLIE_PROFILE);
    assert_eq!(current(&app), Snowflake(common::CHARLIE));
}

#[test]
fn a_click_opens_it_where_the_target_is_and_its_buttons_reach_the_store() {
    let mut app = app();
    let mut local = Local::default();
    let bounds = Rectangle::new(Point::new(1024.0, 300.0), Size::new(248.0, 40.0));
    open(&mut app, &mut local, ADA, bounds);
    let popout = profile::popout(&app).expect("open");
    assert_eq!(popout.user_id, Snowflake(ADA));
    assert_eq!(popout.anchor.x, 1024.0);
    assert_eq!(popout.anchor.width, 248.0);

    let message = main::update(
        &mut local,
        main::Message::Profile(profile_popout::Message::Message(Snowflake(ADA))),
        &app,
    );
    assert!(
        matches!(message.as_slice(), [UserAction::MessageUser { user_id, confirmed: false }] if *user_id == Snowflake(ADA))
    );
    let edit = main::update(
        &mut local,
        main::Message::Profile(profile_popout::Message::EditProfile),
        &app,
    );
    assert!(matches!(
        edit.as_slice(),
        [UserAction::OpenSettings(Some(SettingsTab::MyProfile))]
    ));
    let close = main::update(
        &mut local,
        main::Message::Profile(profile_popout::Message::Close),
        &app,
    );
    assert!(matches!(close.as_slice(), [UserAction::CloseProfile]));
    // Spoilers and the banner hover change nothing in the store.
    assert!(
        main::update(
            &mut local,
            main::Message::Profile(profile_popout::Message::BannerHovered(true)),
            &app
        )
        .is_empty()
    );
    assert!(local.media.is_hovered(media::Hovered::ProfileBanner));
}

fn wanted(app: &App, local: &Local) -> (Vec<String>, Vec<String>) {
    let (still, animated) = media::wanted(&main::model_with(app, &local.member_list), app, local);
    let strings = |urls: Vec<Url>| urls.into_iter().map(String::from).collect();
    (strings(still), strings(animated))
}

#[test]
fn it_wants_the_member_banner_and_the_avatar() {
    let mut app = app();
    let mut local = Local::default();
    open(&mut app, &mut local, ADA, Rectangle::default());
    answer(&mut app, ADA, PROFILE);
    let (still, _) = wanted(&app, &local);
    assert!(still.contains(
        &"https://fluxer.forked.io/media/guilds/1554245914976059392/users/1554240000000000002/banners/4f1e8a2d6c3b7095.webp?size=600"
            .to_owned()
    ));
}

#[test]
fn an_animated_banner_plays_with_gif_autoplay_and_the_avatar_always() {
    let mut app = app();
    let mut local = Local::default();
    open(&mut app, &mut local, common::CHARLIE, Rectangle::default());
    answer(&mut app, common::CHARLIE, CHARLIE_PROFILE);
    let (_, animated) = wanted(&app, &local);
    let charlie = common::CHARLIE;
    assert!(
        animated.contains(&format!(
            "https://fluxer.forked.io/media/banners/{charlie}/a_3c8e1f7d2b9a4650.webp?size=600&animated=true"
        )),
        "{animated:?}"
    );
    assert!(
        animated
            .iter()
            .any(|url| url.contains(&format!("avatars/{charlie}/a_"))),
        "{animated:?}"
    );
}

// Daily use 38 (spec §3.10, #217, #218): the popout's details, "View full profile" and the
// other users that open it.

const GRACE_PROFILE: &str = include_str!("../../../fixtures/dailyuse/profile_grace.json");

/// The `dailyuse` app with Grace's popout open in Forked and her profile answered: badges,
/// voice activity ("Small room"), a time zone and two connections.
fn grace_popout() -> (App, Local) {
    let mut app = common::dailyuse_app();
    let mut local = Local::default();
    let bounds = Rectangle::new(Point::new(1024.0, 300.0), Size::new(248.0, 40.0));
    let actions = main::update(
        &mut local,
        main::Message::OpenProfile {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(GUILD),
            bounds,
        },
        &app,
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    answer(&mut app, common::GRACE, GRACE_PROFILE);
    (app, local)
}

#[test]
fn popout_section_order() {
    use profile_popout::Section;
    let mut app = common::dailyuse_app();
    let mut local = Local::default();
    // Every section shows: a custom status, the Moderators role, and a limited profile
    // (its notice).
    let presence = serde_json::json!({
        "op": 0, "t": "PRESENCE_UPDATE", "s": 9,
        "d": {
            "user": {"id": common::GRACE.to_string(), "username": "grace", "discriminator": "0000"},
            "status": "online", "afk": false, "mobile": false,
            "custom_status": {"text": "Friday voice night"},
            "guild_id": GUILD.to_string(),
        },
    });
    app.apply(CoreEvent::Gateway(common::dispatch(&presence.to_string())));
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .and_then(|guild| guild.members.get_mut(&Snowflake(common::GRACE)))
        .expect("grace is a member of Forked")
        .roles
        .push(Snowflake(1_554_245_932_155_928_576));
    let actions = main::update(
        &mut local,
        main::Message::OpenProfile {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(GUILD),
            bounds: Rectangle::default(),
        },
        &app,
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let mut profile: serde_json::Value = serde_json::from_str(GRACE_PROFILE).expect("profile");
    profile["profile_limited"] = serde_json::json!(true);
    answer(&mut app, common::GRACE, &profile.to_string());
    let popout = profile::popout(&app).expect("open");
    // `UserProfilePopout.tsx:289-375`: the notices, the name, custom status, voice activity,
    // bio, local time, membership, roles, then the connections.
    assert_eq!(
        profile_popout::sections(&popout),
        vec![
            Section::Notices,
            Section::Names,
            Section::CustomStatus,
            Section::VoiceActivity,
            Section::Bio,
            Section::LocalTime,
            Section::MemberSince,
            Section::Roles,
            Section::Connections,
        ]
    );
    assert_eq!(popout.badges.len(), 2);
}

#[test]
fn view_full_profile_and_voice_activity_reach_the_store() {
    let (app, mut local) = grace_popout();
    assert_actions!(
        main::update(
            &mut local,
            main::Message::Profile(profile_popout::Message::ViewFullProfile),
            &app,
        ),
        vec![UserAction::OpenProfileModal {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(GUILD),
            tab: flaxative_core::ProfileTab::Overview,
        }]
    );
    // The voice card's channel opens in its community (#656) and closes the popout.
    let channel = Snowflake(1_554_245_923_565_993_997);
    assert_actions!(
        main::update(
            &mut local,
            main::Message::Profile(profile_popout::Message::Voice {
                guild_id: Some(GUILD),
                channel_id: channel,
            }),
            &app,
        ),
        vec![
            UserAction::CloseProfile,
            UserAction::SelectGuild(Some(GUILD)),
            UserAction::SelectChannel(channel)
        ]
    );
}

#[test]
fn shift_click_mentions() {
    let app = app();
    let mut local = Local::default();
    let shift = iced::keyboard::Modifiers::SHIFT;
    let _ = main::update(
        &mut local,
        main::Message::Expressions(main::expressions::Message::Modifiers(shift)),
        &app,
    );
    let click = main::Message::OpenProfile {
        user_id: Snowflake(ADA),
        guild_id: Some(GUILD),
        bounds: Rectangle::default(),
    };
    assert_actions!(
        main::update(&mut local, click.clone(), &app),
        vec![UserAction::MentionUser {
            user_id: Snowflake(ADA),
            channel_id: None,
        }]
    );
    // Shift with Ctrl is not Shift alone: the popout opens.
    let _ = main::update(
        &mut local,
        main::Message::Expressions(main::expressions::Message::Modifiers(
            shift | iced::keyboard::Modifiers::CTRL,
        )),
        &app,
    );
    assert!(matches!(
        main::update(&mut local, click, &app).as_slice(),
        [UserAction::OpenProfile { .. }]
    ));
}

/// The display name's size follows its length (`.profileDisplayName`, #218):
/// `clamp(1.0625rem, 30rem / length, 1.25rem)`, the length in characters.
#[test]
fn a_long_display_name_is_drawn_smaller() {
    assert_eq!(profile_popout::name_size(""), 20.0);
    assert_eq!(profile_popout::name_size("Ada"), 20.0);
    assert_eq!(profile_popout::name_size(&"a".repeat(24)), 20.0);
    assert!((profile_popout::name_size(&"a".repeat(25)) - 19.2).abs() < 1e-4);
    assert!((profile_popout::name_size(&"a".repeat(28)) - 480.0 / 28.0).abs() < 1e-4);
    assert_eq!(profile_popout::name_size(&"a".repeat(29)), 17.0);
    assert_eq!(profile_popout::name_size(&"a".repeat(200)), 17.0);
    // Characters, not bytes.
    assert_eq!(profile_popout::name_size(&"é".repeat(20)), 20.0);
}

/// Roles for moderators (#217): with `MANAGE_ROLES` the section shows even for a member
/// without roles, saying so; without the permission it stays out.
#[test]
fn a_member_without_roles_shows_the_section_to_role_managers() {
    let mut app = app();
    let mut local = Local::default();
    open(&mut app, &mut local, ADA, Rectangle::default());
    // Ada has no roles in the fixture guild.
    if let Some(member) = app
        .guilds
        .by_id
        .get_mut(&GUILD)
        .and_then(|guild| guild.members.get_mut(&Snowflake(ADA)))
    {
        member.roles.clear();
    }
    let popout = profile::popout(&app).expect("open");
    assert!(popout.roles.is_empty());
    // The signed-in user owns the guild: every permission.
    assert!(popout.can_manage_roles);
    assert!(profile_popout::sections(&popout).contains(&profile_popout::Section::Roles));
    assert_eq!(
        profile::NO_ROLES,
        "This user has no roles in this community."
    );

    // Not the owner, no role that grants it: no section.
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = Snowflake(ADA);
    let popout = profile::popout(&app).expect("open");
    assert!(!popout.can_manage_roles);
    assert!(!profile_popout::sections(&popout).contains(&profile_popout::Section::Roles));
}

/// Adding and removing a role from the profile (#217; `RoleManagement.tsx`): a role the
/// owner may manage is removable from its pill; "Add role" opens the community's roles as
/// checkboxes over the profile, and a checkbox toggles the role with the menu left open.
#[test]
fn roles_are_added_and_removed_from_the_popout() {
    use flaxative_core::admin::{AdminAction, MemberAction};
    use flaxative_core::menus::MenuItemKind;
    use main::menus;

    let mut app = app();
    let mut local = Local::default();
    open(&mut app, &mut local, ADA, Rectangle::default());
    let mods = Snowflake(900);
    let helpers = Snowflake(901);
    {
        let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
        for (id, name, position) in [(mods, "Mods", 2), (helpers, "Helpers", 1)] {
            let role: fluxer_proto::Role = serde_json::from_value(serde_json::json!({
                "id": id.to_string(), "name": name, "color": 0x00_33_66, "position": position
            }))
            .expect("role");
            guild.roles.insert(id, role);
        }
        let ada = guild.members.get_mut(&Snowflake(ADA)).expect("ada");
        ada.roles = vec![helpers];
    }
    let popout = profile::popout(&app).expect("open");
    let pills: Vec<(&str, bool)> = popout
        .roles
        .iter()
        .map(|role| (role.name.as_str(), role.removable))
        .collect();
    assert_eq!(pills, [("Helpers", true)]);
    assert_eq!(
        profile_popout::managed_by_viewer(&popout),
        Some((GUILD, Snowflake(ADA)))
    );
    assert_eq!(profile::remove_role_label("Helpers"), "Remove role Helpers");

    // The pill's X.
    let toggle = |role_id| {
        UserAction::Admin(AdminAction::Member(MemberAction::ToggleRole {
            guild_id: GUILD,
            user_id: Snowflake(ADA),
            role_id,
        }))
    };
    let removed = main::update(
        &mut local,
        main::Message::Profile(profile_popout::Message::RemoveRole {
            guild_id: GUILD,
            user_id: Snowflake(ADA),
            role_id: helpers,
        }),
        &app,
    );
    assert_actions!(removed, [toggle(helpers)]);

    // "Add role": the menu under the button, every role highest first.
    let opened = main::update(
        &mut local,
        main::Message::Profile(profile_popout::Message::AddRole {
            guild_id: GUILD,
            user_id: Snowflake(ADA),
            bounds: Rectangle::new(Point::new(300.0, 200.0), Size::new(16.0, 16.0)),
        }),
        &app,
    );
    assert!(opened.is_empty());
    let menu = local.account.menus.open.clone().expect("the roles menu");
    assert_eq!(
        menu.target,
        menus::Target::ManageRoles {
            guild_id: GUILD,
            user_id: Snowflake(ADA)
        }
    );
    assert_eq!(menu.position, Point::new(300.0, 216.0));
    let model = menus::model(&app, menu.target);
    let rows: Vec<(&str, Option<bool>)> = model
        .groups
        .iter()
        .flatten()
        .map(|item| {
            let checked = match item.kind {
                MenuItemKind::Toggle { checked, .. } => Some(checked),
                _ => None,
            };
            (item.label.as_str(), checked)
        })
        .collect();
    // The fixture community's own "Moderators" is below the two.
    assert_eq!(
        rows,
        [
            ("Mods", Some(false)),
            ("Helpers", Some(true)),
            ("Moderators", Some(false))
        ]
    );
    // A checkbox sends at once and leaves the menu open.
    let picked = menus::update(
        &mut local.account.menus,
        menus::Message::Pick(0),
        &app,
        false,
    );
    assert_actions!(picked, [toggle(mods)]);
    assert!(local.account.menus.open.is_some());

    // Without MANAGE_ROLES: nothing to remove, no menu.
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = Snowflake(ADA);
    let popout = profile::popout(&app).expect("open");
    assert!(popout.roles.iter().all(|role| !role.removable));
    assert!(profile_popout::managed_by_viewer(&popout).is_none());
    assert!(flaxative_core::menus::manage_roles(&app, GUILD, Snowflake(ADA)).is_empty());
}

/// A community without roles: the roles menu's one row opens Community settings > Roles.
#[test]
fn the_roles_menu_of_a_community_without_roles_points_to_its_settings() {
    let mut app = app();
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.roles.retain(|id, _| *id == GUILD);
    let model = flaxative_core::menus::manage_roles(&app, GUILD, Snowflake(ADA));
    let labels: Vec<&str> = model
        .groups
        .iter()
        .flatten()
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(
        labels,
        ["No roles yet. Add roles in Community settings > Roles"]
    );
}

/// The X of a removable pill reads on its role's colour (`getBestContrastColor`).
#[test]
fn the_remove_icon_contrasts_with_the_role_colour() {
    assert!(profile_popout::contrast_is_black(0));
    assert!(profile_popout::contrast_is_black(0xff_ff_ff));
    assert!(profile_popout::contrast_is_black(0xf1_c4_0f));
    assert!(!profile_popout::contrast_is_black(0x00_00_01));
    assert!(!profile_popout::contrast_is_black(0x58_65_f2));
}

/// Hover prefetch (#218): a member row and a message author are profile triggers; entering
/// and leaving them tells the store, which fetches after 220 ms of rest.
#[test]
fn member_rows_and_authors_tell_the_store_when_hovered() {
    let app = app();
    let mut local = Local::default();
    let entered = main::update(
        &mut local,
        main::Message::Hover(media::Hovered::MemberRow(Snowflake(ADA))),
        &app,
    );
    assert_actions!(
        entered,
        [UserAction::HoverProfile {
            user_id: Snowflake(ADA),
            guild_id: app.ui.selected_guild,
            hovered: true,
        }]
    );
    let left = main::update(
        &mut local,
        main::Message::Unhover(media::Hovered::MemberRow(Snowflake(ADA))),
        &app,
    );
    assert_actions!(
        left,
        [UserAction::HoverProfile {
            user_id: Snowflake(ADA),
            guild_id: app.ui.selected_guild,
            hovered: false,
        }]
    );
    let author = main::update(
        &mut local,
        main::Message::Messages(main::messages::Message::HoverProfile {
            user_id: Snowflake(ADA),
            hovered: true,
        }),
        &app,
    );
    assert!(
        matches!(
            author.as_slice(),
            [UserAction::HoverProfile { user_id, hovered: true, .. }] if *user_id == Snowflake(ADA)
        ),
        "{author:?}"
    );
    // A reply's author, a system message's name and a voice participant too.
    for message in [
        main::Message::Messages(main::messages::Message::Reply(
            flaxative_ui::widgets::message_content::reply_preview::Message::HoverProfile {
                user_id: Snowflake(ADA),
                hovered: true,
            },
        )),
        main::Message::Messages(main::messages::Message::System(
            flaxative_ui::widgets::message_content::system::Message::HoverProfile {
                user_id: Snowflake(ADA),
                hovered: true,
            },
        )),
        main::Message::HoverProfile {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            hovered: true,
        },
    ] {
        let actions = main::update(&mut local, message, &app);
        assert!(
            matches!(
                actions.as_slice(),
                [UserAction::HoverProfile { user_id, hovered: true, .. }] if *user_id == Snowflake(ADA)
            ),
            "{actions:?}"
        );
    }
}

/// The bio's emoji are drawn as images (#295): the open popout wants the Twemoji of its
/// Unicode emoji and the image of its custom emoji.
#[test]
fn it_wants_the_bio_emoji() {
    let mut app = app();
    let mut local = Local::default();
    open(&mut app, &mut local, ADA, Rectangle::default());
    let mut value: serde_json::Value = serde_json::from_str(PROFILE).expect("profile fixture");
    value["user_profile"]["bio"] = serde_json::json!("Hello 😄 <:blob:1533494601170563073>");
    if value["guild_member_profile"].is_object() {
        value["guild_member_profile"]["bio"] = value["user_profile"]["bio"].clone();
    }
    answer(&mut app, ADA, &value.to_string());
    let (still, _) = wanted(&app, &local);
    let urls = profile_popout::bio_emoji_urls(&app, "Hello 😄 <:blob:1533494601170563073>");
    assert_eq!(urls.len(), 2, "{urls:?}");
    for url in urls {
        assert!(
            still.contains(&String::from(url.clone())),
            "{url} in {still:?}"
        );
    }
}
