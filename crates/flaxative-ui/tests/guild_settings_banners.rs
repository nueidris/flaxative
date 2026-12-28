//! Community settings' Banners tab (Member cosmetics plan Task 31; spec §5.8): who sees it,
//! the grid of still pictures that play while hovered, the upload with its 5:1 centre-crop
//! preview (Q10), rename and delete by the permission rules, and the count against the limit.
//!
//! Every store here is on a local instance (`common::cosmetics`: `127.0.0.1:4567`, media on
//! `127.0.0.2:4568`), and no effect of these tests is carried out.

use std::sync::Arc;
use std::time::Duration;

use flaxative_core::admin::guild::{GuildTab, settings_model};
use flaxative_core::admin::{AdminAction, SettingsTabRef};
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreError, CoreEvent, Effect, EffectId, UserAction,
};
use flaxative_ui::images::{
    Frame, ImageError, ImageLoader, Images, LoadedImage, RestrictedBytes, RestrictedKind,
};
use flaxative_ui::screens::entity_settings::guild::banners::{
    self, CROP_HEIGHT, CROP_WIDTH, Message, centre_crop, count_text, crop_preview,
};
use flaxative_ui::screens::main::media::{self, Hovered};
use fluxer_proto::models::Nameplate;
use fluxer_proto::{Permissions, Snowflake};
use iced::futures::future::BoxFuture;
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};

mod common;
mod headless;
use common::GUILD;
use common::cosmetics::{app_from_ready, ready};

/// The user, charlie, with the Moderators role.
const ME: u64 = common::CHARLIE;
/// The Moderators role of the `dailyuse` READY's "Forked".
const MODERATORS: &str = "1554245932155928576";
/// Forked's banners: "Harbour lights" (still, by ada), "Fireflies" (animated, by charlie)
/// and "Lanterns" (still, by ada).
const HARBOUR: Snowflake = Snowflake(1_560_000_000_000_000_301);
const FIREFLIES: Snowflake = Snowflake(1_560_000_000_000_000_302);
const LANTERNS: Snowflake = Snowflake(1_560_000_000_000_000_303);

/// The `dailyuse` READY with Moderators also holding `extra`, on a server with member
/// cosmetics when `cosmetics`.
fn app_with(cosmetics: bool, extra: Permissions) -> App {
    let frame = ready_with(cosmetics, extra);
    let mut app = app_from_ready(cosmetics, &frame);
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    app
}

/// The READY [`app_with`] logs in with.
fn ready_with(cosmetics: bool, extra: Permissions) -> Value {
    ready_wearing(cosmetics, extra, &[])
}

/// [`ready_with`], the members of `wearing` wearing their banners in Forked.
fn ready_wearing(cosmetics: bool, extra: Permissions, wearing: &[(u64, (u64, &str))]) -> Value {
    let mut frame = ready(cosmetics, wearing);
    let guild = frame["d"]["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(GUILD.0.to_string()))
        .expect("Forked");
    for role in guild["roles"].as_array_mut().expect("roles") {
        if role["id"] == json!(MODERATORS) {
            let base: u64 = role["permissions"]
                .as_str()
                .and_then(|bits| bits.parse().ok())
                .expect("permissions");
            role["permissions"] = json!((base | extra.bits()).to_string());
        }
    }
    frame
}

fn user_json(id: u64, username: &str, global: Option<&str>) -> Value {
    json!({
        "id": id.to_string(), "username": username, "discriminator": "0000",
        "global_name": global, "avatar": null, "avatar_color": null, "flags": 0,
    })
}

/// Forked's three banners, as `GET /guilds/{id}/nameplates` answers.
fn forked_banners() -> Vec<Nameplate> {
    let plate = |id: Snowflake, name: &str, asset: &str, animated: bool, by: Value, worn: u32| {
        json!({
            "id": id.0.to_string(), "guild_id": GUILD.0.to_string(), "name": name,
            "asset": asset, "animated": animated, "user": by, "worn_by": worn,
        })
    };
    let ada = user_json(common::ADA, "ada", Some("Ada L."));
    let charlie = user_json(ME, "charlie", Some("Charlie"));
    serde_json::from_value(json!([
        plate(HARBOUR, "Harbour lights", "c0ffee12", false, ada.clone(), 3),
        plate(FIREFLIES, "Fireflies", "a_deadbeef", true, charlie, 0),
        plate(LANTERNS, "Lanterns", "1a2b3c4d", false, ada, 1),
    ]))
    .expect("nameplates")
}

/// Community settings of Forked opened on Banners; what the store asked for.
fn open_banners(app: &mut App) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Banners),
        },
    )))
}

/// [`open_banners`], and the list answered.
fn banners_open(app: &mut App) {
    open_banners(app);
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates: forked_banners(),
    }));
}

fn cosmetics_requests(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } if req.is_cosmetics() => Some(format!("{req:?}")),
            _ => None,
        })
        .collect()
}

fn debug<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

#[test]
fn tab_visible_with_create_or_manage_expressions_and_capability() {
    let tabs = |app: &App| {
        settings_model(app)
            .expect("settings open")
            .nav
            .iter()
            .flat_map(|group| group.tabs.clone())
            .collect::<Vec<_>>()
    };
    for (extra, shown) in [
        (Permissions::CREATE_EXPRESSIONS, true),
        (Permissions::MANAGE_EXPRESSIONS, true),
        // Without either: no tab.
        (Permissions::empty(), false),
    ] {
        for cosmetics in [true, false] {
            // MANAGE_GUILD so that the settings open (on the Overview) in every case.
            let mut app = app_with(cosmetics, extra | Permissions::MANAGE_GUILD);
            let effects = open_banners(&mut app);
            let visible = shown && cosmetics;
            assert_eq!(
                tabs(&app).contains(&GuildTab::Banners),
                visible,
                "{extra:?}, cosmetics {cosmetics}"
            );
            assert_eq!(banners::model(&app, GUILD).is_some(), visible);
            // The tab asks for the community's list when it opens, and nothing at all is
            // asked of a server without member cosmetics.
            let asked = cosmetics_requests(&effects);
            // (MANAGE_GUILD also fetches the blocklist for Moderation.)
            let lists = asked
                .iter()
                .filter(|asked| **asked == debug(&ApiRequest::GuildNameplates(GUILD)))
                .count();
            if visible {
                assert_eq!(lists, 1, "{extra:?}: {asked:?}");
            } else if !cosmetics {
                assert!(asked.is_empty(), "{asked:?}");
            } else {
                assert_eq!(lists, 0, "{asked:?}");
            }
        }
    }
}

#[test]
fn opening_the_tab_again_does_not_ask_twice() {
    // With MANAGE_GUILD the settings open on the Overview.
    let mut app = app_with(
        true,
        Permissions::CREATE_EXPRESSIONS | Permissions::MANAGE_GUILD,
    );
    let effects = app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        },
    )));
    // Not on the tab: nothing yet.
    assert!(!cosmetics_requests(&effects).contains(&debug(&ApiRequest::GuildNameplates(GUILD))));
    let select = |app: &mut App, tab| {
        app.apply(CoreEvent::User(UserAction::Admin(AdminAction::SelectTab(
            SettingsTabRef::Guild(tab),
        ))))
    };
    let effects = select(&mut app, GuildTab::Banners);
    assert_eq!(
        cosmetics_requests(&effects),
        vec![debug(&ApiRequest::GuildNameplates(GUILD))]
    );
    // On its way: not asked again.
    select(&mut app, GuildTab::Overview);
    assert!(cosmetics_requests(&select(&mut app, GuildTab::Banners)).is_empty());
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates: forked_banners(),
    }));
    // Known: kept (`GUILD_NAMEPLATES_UPDATE` keeps it fresh).
    select(&mut app, GuildTab::Overview);
    assert!(cosmetics_requests(&select(&mut app, GuildTab::Banners)).is_empty());
    let page = banners::model(&app, GUILD).expect("the tab");
    assert!(!page.loading);
    assert_eq!(page.tab.rows.len(), 3);
}

/// The id of the `GuildNameplates(GUILD)` request among `effects`.
fn list_request(effects: &[Effect]) -> Option<EffectId> {
    effects.iter().find_map(|effect| match effect {
        Effect::Api {
            id,
            req: ApiRequest::GuildNameplates(guild),
        } if *guild == GUILD => Some(*id),
        _ => None,
    })
}

/// The id of the cosmetics write among `effects` (upload or rename).
fn write_request(effects: &[Effect]) -> EffectId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::CreateNameplate { .. } | ApiRequest::RenameNameplate { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("a write")
}

fn server_error() -> CoreError {
    CoreError::Http {
        status: 500,
        code: None,
        message: "Internal Server Error".to_owned(),
    }
}

#[test]
fn a_reconnect_asks_for_the_open_tabs_list_again() {
    // Review of PR #1487: READY forgets the lists while the tab stays open.
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let effects = app.apply(CoreEvent::Gateway(common::dispatch(
        &ready_with(true, Permissions::CREATE_EXPRESSIONS).to_string(),
    )));
    assert_eq!(
        app.admin.guild_settings.as_ref().map(|open| open.tab),
        Some(GuildTab::Banners),
        "the settings stay open"
    );
    assert!(
        list_request(&effects).is_some(),
        "{:?}",
        cosmetics_requests(&effects)
    );
    assert!(banners::model(&app, GUILD).expect("the tab").loading);
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates: forked_banners(),
    }));
    assert_eq!(
        banners::model(&app, GUILD).expect("the tab").tab.rows.len(),
        3
    );
}

#[test]
fn a_failed_list_says_so_and_try_again_asks_again() {
    // Review of PR #1487: a failed fetch left the page without grid, empty line or error.
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    let id = list_request(&open_banners(&mut app)).expect("asked");
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: server_error(),
    });
    // Not asked again by itself: a server that keeps failing is not hammered.
    assert!(list_request(&effects).is_none());
    let page = banners::model(&app, GUILD).expect("the tab");
    assert!(page.failed && !page.loading);
    {
        let texts = page_texts(&app, &banners::State::default());
        for expected in [banners::LOAD_ERROR, banners::TRY_AGAIN] {
            assert!(
                texts.iter().any(|text| text == expected),
                "{expected:?} in {texts:?}"
            );
        }
        assert!(!texts.iter().any(|text| text == banners::NO_BANNERS));
    }
    // Another event does not ask either.
    assert!(list_request(&app.apply(CoreEvent::User(UserAction::WindowFocus(true)))).is_none());
    // "Try again" does.
    let mut state = banners::State::default();
    let actions = banners::update(&mut state, Message::Retry, &app);
    assert_eq!(actions.len(), 1);
    let effects = app.apply(CoreEvent::User(actions.into_iter().next().expect("one")));
    assert!(list_request(&effects).is_some());
    let page = banners::model(&app, GUILD).expect("the tab");
    assert!(!page.failed && page.loading);
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates: forked_banners(),
    }));
    assert_eq!(
        banners::model(&app, GUILD).expect("the tab").tab.rows.len(),
        3
    );
}

#[test]
fn leaving_the_tab_forgets_its_hover() {
    // Review of PR #1487: a hover kept after the tab closed played the banner when it
    // reopened, with no pointer on it and from the middle of the animation.
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let mut state = media::State::default();
    state.hover(Hovered::Nameplate(FIREFLIES));
    banners::sync_hover(&mut state, &app);
    assert!(
        state.is_hovered(Hovered::Nameplate(FIREFLIES)),
        "still open"
    );
    // Escape.
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::CloseSettings,
    )));
    banners::sync_hover(&mut state, &app);
    assert!(!state.is_hovered(Hovered::Nameplate(FIREFLIES)));
    open_banners(&mut app);
    assert_eq!(banners::wanted(&app, &state).1, None);
    // Another hover target is not the tab's to forget.
    let mut state = media::State::default();
    state.hover(Hovered::MemberRow(Snowflake(common::ADA)));
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::CloseSettings,
    )));
    banners::sync_hover(&mut state, &app);
    assert!(state.is_hovered(Hovered::MemberRow(Snowflake(common::ADA))));
}

#[test]
fn a_snapshot_from_before_the_submit_does_not_close_or_reopen_the_form() {
    // Review of PR #1487: snapshots come over a watch channel, so one published before the
    // runtime took "Upload" can be read after it.
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let mut state = banners::State::default();
    let file = FileRef {
        id: 11,
        source: FileSource::Path("/pictures/x.png".into()),
        name: "x.png".to_owned(),
        size: 400,
        content_type: "image/png".to_owned(),
    };
    banners::update(&mut state, Message::Picked(Some(file)), &app);
    // A: the snapshot before the upload is neither busy nor refused, yet the form stays.
    banners::update(&mut state, Message::Name("Harbour".to_owned()), &app);
    let before = app.clone();
    let actions = banners::update(&mut state, Message::Submit, &app);
    let effects = app.apply(CoreEvent::User(actions.into_iter().next().expect("one")));
    banners::sync(&mut state, &before);
    assert!(state.upload.is_some());
    assert!(banners::update(&mut state, Message::Submit, &before).is_empty());
    // The upload fails: the form, its file and its name are still there to send again.
    app.apply(CoreEvent::EffectFailed {
        id: write_request(&effects),
        error: server_error(),
    });
    banners::sync(&mut state, &app);
    let form = state.upload.as_ref().expect("kept");
    assert_eq!((form.file.id, form.name.as_str()), (11, "Harbour"));
    // B: sent again; a snapshot from before, which still shows the refusal, changes nothing.
    let refused = app.clone();
    let actions = banners::update(&mut state, Message::Submit, &app);
    assert_eq!(actions.len(), 1);
    let effects = app.apply(CoreEvent::User(actions.into_iter().next().expect("one")));
    banners::sync(&mut state, &refused);
    assert!(banners::update(&mut state, Message::Submit, &refused).is_empty());
    banners::sync(&mut state, &app);
    assert!(state.upload.is_some(), "on its way");
    let created: Nameplate = serde_json::from_value(json!({
        "id": "1560000000000000305", "guild_id": GUILD.0.to_string(),
        "name": "Harbour", "asset": "0f0f0f0f", "animated": false,
    }))
    .expect("a nameplate");
    app.apply(CoreEvent::Api(ApiResult::NameplateCreated {
        id: write_request(&effects),
        guild_id: GUILD,
        nameplate: Box::new(created),
    }));
    banners::sync(&mut state, &app);
    assert!(state.upload.is_none(), "taken: the form closes");

    // The same for a rename.
    let mut state = banners::State::default();
    banners::update(&mut state, Message::Rename(FIREFLIES), &app);
    banners::update(&mut state, Message::RenameInput("Glow".to_owned()), &app);
    let before = app.clone();
    let actions = banners::update(&mut state, Message::SaveRename, &app);
    let effects = app.apply(CoreEvent::User(actions.into_iter().next().expect("one")));
    banners::sync(&mut state, &before);
    assert!(state.renaming.is_some());
    app.apply(CoreEvent::EffectFailed {
        id: write_request(&effects),
        error: server_error(),
    });
    banners::sync(&mut state, &app);
    let refused = app.clone();
    let actions = banners::update(&mut state, Message::SaveRename, &app);
    assert_eq!(actions.len(), 1);
    app.apply(CoreEvent::User(actions.into_iter().next().expect("one")));
    banners::sync(&mut state, &refused);
    assert!(banners::update(&mut state, Message::SaveRename, &refused).is_empty());
    assert!(state.renaming.is_some());
}

/// A picture of one colour, `width` × `height`.
fn solid(width: u32, height: u32, colour: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(width, height, Rgba(colour))
}

#[test]
fn grid_shows_still_previews_animating_on_hover() {
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let page = banners::model(&app, GUILD).expect("the tab");
    let row = |id| {
        page.tab
            .rows
            .iter()
            .find(|row| row.id == id)
            .expect("listed")
            .clone()
    };
    let fireflies = row(FIREFLIES);
    let harbour = row(HARBOUR);
    let mut state = media::State::default();
    // Every banner's still picture at the 1x size (a scale factor of 1), nothing animated.
    let (still, animated) = banners::wanted(&app, &state);
    assert_eq!(still.len(), 3);
    for url in &still {
        assert!(url.path().starts_with("/media/nameplates/"), "{url}");
        assert!(url.query().is_some_and(|q| q.contains("size=320")), "{url}");
        assert!(
            !url.query().is_some_and(|q| q.contains("animated")),
            "{url}"
        );
    }
    assert_eq!(animated, None);
    let still_of = |row: &flaxative_core::selectors::cosmetics::BannerRow| {
        row.banner.as_ref().expect("pictures").still_1x.clone()
    };
    let animated_url = fireflies
        .banner
        .as_ref()
        .and_then(|banner| banner.animated_1x.clone())
        .expect("Fireflies animates");
    state.images.insert(
        still_of(&fireflies),
        LoadedImage::Still(solid(320, 64, [9, 9, 9, 255])),
    );
    state.images.insert(
        still_of(&harbour),
        LoadedImage::Still(solid(320, 64, [7, 7, 7, 255])),
    );
    let delay = Duration::from_millis(100);
    state.images.insert(
        animated_url.clone(),
        LoadedImage::Animated(vec![
            Frame {
                image: solid(320, 64, [255, 0, 0, 255]),
                delay,
            },
            Frame {
                image: solid(320, 64, [0, 255, 0, 255]),
                delay,
            },
        ]),
    );
    let still_handle = state.images.get(&still_of(&fireflies)).cloned();
    assert_eq!(banners::picture(&app, &state, &fireflies), still_handle);

    // Hovered some time into the window's clock: the animation from its first frame.
    state.elapsed = Duration::from_millis(1_234);
    state.hover(Hovered::Nameplate(FIREFLIES));
    let (_, animated) = banners::wanted(&app, &state);
    assert_eq!(animated.as_ref(), Some(&animated_url));
    let frames = state.images.picture(&animated_url).expect("loaded");
    assert_eq!(
        banners::picture(&app, &state, &fireflies),
        Some(frames.frame_at(Duration::ZERO).clone())
    );
    state.elapsed += Duration::from_millis(150);
    assert_eq!(
        banners::picture(&app, &state, &fireflies),
        Some(frames.frame_at(Duration::from_millis(150)).clone())
    );
    assert_ne!(
        frames.frame_at(Duration::ZERO),
        frames.frame_at(Duration::from_millis(150))
    );
    // Another banner stays still.
    assert_eq!(
        banners::picture(&app, &state, &harbour),
        state.images.get(&still_of(&harbour)).cloned()
    );
    // Not while playback is not allowed (the window lost the focus).
    app.apply(CoreEvent::User(UserAction::WindowFocus(false)));
    assert_eq!(banners::wanted(&app, &state).1, None);
    assert_eq!(banners::picture(&app, &state, &fireflies), still_handle);
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    // Left: the still picture again.
    state.unhover(Hovered::Nameplate(FIREFLIES));
    assert_eq!(banners::wanted(&app, &state).1, None);
    assert_eq!(banners::picture(&app, &state, &fireflies), still_handle);
}

#[test]
fn hovering_a_picture_tells_the_media_state() {
    use flaxative_ui::screens::entity_settings::guild;
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let model = guild::model(&app).expect("settings open");
    let media = media::State::default();
    let state = guild::State::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 1600.0));
    let mut frame = harness.frame(guild::view(&app, &model, &state, &media));
    let name = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == "Fireflies")
        .map(|(_, bounds)| bounds)
        .expect("the tile's name");
    // The picture is right above the name.
    let at = iced::Point::new(name.x + 40.0, name.y - 20.0);
    let messages = harness.event(
        &mut frame,
        at,
        &iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: at }),
    );
    assert!(
        messages.iter().any(|message| matches!(
            message,
            guild::Message::Banners(Message::Hover(id, true)) if *id == FIREFLIES
        )),
        "{messages:?}"
    );
}

#[test]
fn upload_shows_a_5_to_1_centre_crop_preview() {
    // The widest 5:1 rectangle in the middle.
    assert_eq!(centre_crop(1000, 1000), (0, 400, 1000, 200));
    assert_eq!(centre_crop(2000, 100), (750, 0, 500, 100));
    assert_eq!(centre_crop(640, 128), (0, 0, 640, 128));
    assert_eq!(centre_crop(320, 64), (0, 0, 320, 64));
    assert_eq!(centre_crop(0, 10), (0, 0, 0, 0));
    // A tall picture keeps its middle band; a wide one its middle columns.
    let mut tall = solid(1000, 1000, [0, 0, 255, 255]);
    for y in 400..600 {
        for x in 0..1000 {
            tall.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        }
    }
    let cut = crop_preview(&tall).expect("a preview");
    assert_eq!((cut.width(), cut.height()), (CROP_WIDTH, CROP_HEIGHT));
    assert!(cut.pixels().all(|pixel| pixel.0 == [255, 0, 0, 255]));
    let mut wide = solid(2000, 100, [0, 0, 255, 255]);
    for y in 0..100 {
        for x in 750..1250 {
            wide.put_pixel(x, y, Rgba([0, 255, 0, 255]));
        }
    }
    let cut = crop_preview(&wide).expect("a preview");
    assert!(cut.pixels().all(|pixel| pixel.0 == [0, 255, 0, 255]));

    // The flow: "Upload banner" asks for the dialog, the pick is read, the preview is cut.
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let mut state = banners::State::default();
    assert!(banners::update(&mut state, Message::Upload, &app).is_empty());
    assert!(state.take_pick_request());
    assert!(!state.take_pick_request());
    let file = FileRef {
        id: 7,
        source: FileSource::Path("/pictures/harbour at night.png".into()),
        name: "harbour at night.png".to_owned(),
        size: 40_000,
        content_type: "image/png".to_owned(),
    };
    banners::update(&mut state, Message::Picked(Some(file.clone())), &app);
    let read = state.take_read_request().expect("the pick is read");
    assert_eq!(read.file.id, 7);
    assert_eq!(
        read.path,
        std::path::PathBuf::from("/pictures/harbour at night.png")
    );
    let form = state.upload.as_ref().expect("the form");
    assert_eq!(form.name, "harbour at night");
    assert!(form.reading && form.preview.is_none());
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(tall)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("a PNG");
    // The shell decodes it off the UI thread (UI review finding 9) and hands the cut back.
    banners::update(
        &mut state,
        Message::Read {
            file: file.clone(),
            preview: banners::decode_preview(&png),
        },
        &app,
    );
    let form = state.upload.as_ref().expect("the form");
    assert!(!form.reading);
    match form.preview.as_ref().expect("the preview") {
        iced::widget::image::Handle::Rgba {
            width,
            height,
            pixels,
            ..
        } => {
            assert_eq!((*width, *height), (CROP_WIDTH, CROP_HEIGHT));
            assert!(pixels.chunks(4).all(|pixel| pixel == [255, 0, 0, 255]));
        }
        other => panic!("not a cut picture: {other:?}"),
    }
    // "Upload" hands the file to the store, which sends it.
    banners::update(
        &mut state,
        Message::Name("  Harbour at night ".to_owned()),
        &app,
    );
    let actions = banners::update(&mut state, Message::Submit, &app);
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::UploadNameplate {
            guild: GUILD,
            name: "Harbour at night".to_owned(),
            file: file.clone(),
        }])
    );
    // Pressed again while on its way: nothing more.
    assert!(banners::update(&mut state, Message::Submit, &app).is_empty());
    let effects = app.apply(CoreEvent::User(actions.into_iter().next().expect("one")));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api { req: ApiRequest::CreateNameplate { guild_id, name, .. }, .. }
            if *guild_id == GUILD && name == "Harbour at night"
    )));
    // The form stays while the upload is on its way, and closes once the store took it.
    banners::sync(&mut state, &app);
    assert!(state.upload.is_some());
    let created: Nameplate = serde_json::from_value(json!({
        "id": "1560000000000000304", "guild_id": GUILD.0.to_string(),
        "name": "Harbour at night", "asset": "0f0f0f0f", "animated": false,
    }))
    .expect("a nameplate");
    app.apply(CoreEvent::Api(ApiResult::NameplateCreated {
        id: write_request(&effects),
        guild_id: GUILD,
        nameplate: Box::new(created),
    }));
    banners::sync(&mut state, &app);
    assert!(state.upload.is_none());
}

#[test]
fn a_refused_upload_keeps_the_form_and_says_why() {
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let mut state = banners::State::default();
    let file = FileRef {
        id: 8,
        source: FileSource::Path("/pictures/x.png".into()),
        name: "x.png".to_owned(),
        size: 400,
        content_type: "image/png".to_owned(),
    };
    banners::update(&mut state, Message::Picked(Some(file)), &app);
    // A one-letter name: the store refuses it before anything is sent.
    let actions = banners::update(&mut state, Message::Submit, &app);
    let effects = app.apply(CoreEvent::User(actions.into_iter().next().expect("one")));
    assert!(cosmetics_requests(&effects).is_empty());
    banners::sync(&mut state, &app);
    assert!(state.upload.is_some());
    let page = banners::model(&app, GUILD).expect("the tab");
    assert_eq!(
        page.error.as_deref(),
        Some(flaxative_core::cosmetics::actions::NAMEPLATE_NAME_LENGTH)
    );
    // It can be sent again.
    banners::update(&mut state, Message::Name("Longer name".to_owned()), &app);
    assert_eq!(banners::update(&mut state, Message::Submit, &app).len(), 1);
}

#[test]
fn rename_and_delete_follow_permissions() {
    // CREATE_EXPRESSIONS: only the user's own banner ("Fireflies").
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let page = banners::model(&app, GUILD).expect("the tab");
    let editable: Vec<(Snowflake, bool)> = page
        .tab
        .rows
        .iter()
        .zip(&page.editable)
        .map(|(row, editable)| (row.id, *editable))
        .collect();
    assert_eq!(
        editable,
        vec![(HARBOUR, false), (FIREFLIES, true), (LANTERNS, false)]
    );
    let mut state = banners::State::default();
    // Another's banner: neither.
    assert!(banners::update(&mut state, Message::Rename(HARBOUR), &app).is_empty());
    assert!(state.renaming.is_none());
    banners::update(&mut state, Message::Delete(HARBOUR), &app);
    assert!(state.deleting.is_none());
    // Its own: rename sends the new name.
    banners::update(&mut state, Message::Rename(FIREFLIES), &app);
    assert_eq!(
        state.renaming.as_ref().map(|r| r.name.as_str()),
        Some("Fireflies")
    );
    banners::update(
        &mut state,
        Message::RenameInput("Glow worms".to_owned()),
        &app,
    );
    let actions = banners::update(&mut state, Message::SaveRename, &app);
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::RenameNameplate {
            guild: GUILD,
            id: FIREFLIES,
            name: "Glow worms".to_owned(),
        }])
    );
    // Delete asks first.
    let mut state = banners::State::default();
    assert!(banners::update(&mut state, Message::Delete(FIREFLIES), &app).is_empty());
    assert_eq!(state.deleting, Some(FIREFLIES));
    assert!(banners::update(&mut state, Message::CancelDelete, &app).is_empty());
    assert_eq!(state.deleting, None);
    banners::update(&mut state, Message::Delete(FIREFLIES), &app);
    let actions = banners::update(&mut state, Message::ConfirmDelete, &app);
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::DeleteNameplate {
            guild: GUILD,
            id: FIREFLIES,
        }])
    );

    // MANAGE_EXPRESSIONS: every other member's banner, not the user's own (the fork asks
    // its creator for CREATE_EXPRESSIONS), and no upload without CREATE_EXPRESSIONS.
    let mut app = app_with(true, Permissions::MANAGE_EXPRESSIONS);
    banners_open(&mut app);
    let page = banners::model(&app, GUILD).expect("the tab");
    assert_eq!(page.editable, vec![true, false, true]);
    assert!(!page.tab.can_upload);
    let mut state = banners::State::default();
    banners::update(&mut state, Message::Upload, &app);
    assert!(!state.take_pick_request());
    banners::update(&mut state, Message::Delete(HARBOUR), &app);
    assert_eq!(
        debug(&banners::update(&mut state, Message::ConfirmDelete, &app)),
        debug(&vec![UserAction::DeleteNameplate {
            guild: GUILD,
            id: HARBOUR,
        }])
    );
}

fn page_texts(app: &App, state: &banners::State) -> Vec<String> {
    use flaxative_ui::screens::entity_settings::guild;
    let model = guild::model(app).expect("settings open");
    let media = media::State::default();
    let guild_state = guild::State {
        banners: state.clone(),
        ..guild::State::default()
    };
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 1600.0));
    let mut frame = harness.frame(guild::view(app, &model, &guild_state, &media));
    harness.texts(&mut frame)
}

#[test]
fn count_against_limit_shown() {
    assert_eq!(count_text(3, 20), "3 / 20");
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let page = banners::model(&app, GUILD).expect("the tab");
    assert_eq!((page.tab.count, page.tab.limit), (3, 20));
    {
        let texts = page_texts(&app, &banners::State::default());
        assert!(texts.iter().any(|text| text == "3 / 20"), "{texts:?}");
        for expected in [
            banners::TITLE,
            banners::UPLOAD_BANNER,
            "Harbour lights",
            "Fireflies",
            "Lanterns",
            banners::ANIMATED,
            "Uploaded by ada · Worn by 3",
            "Uploaded by Charlie · Worn by 0",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "{expected:?} in {texts:?}"
            );
        }
        // Rename and Delete only under the user's own banner.
        assert_eq!(texts.iter().filter(|t| *t == banners::RENAME).count(), 1);
        assert_eq!(texts.iter().filter(|t| *t == banners::DELETE).count(), 1);
    }
}

#[test]
fn the_upload_form_draws_its_preview_note_and_buttons() {
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let mut state = banners::State::default();
    banners::update(
        &mut state,
        Message::Picked(Some(FileRef {
            id: 9,
            source: FileSource::Clipboard(1),
            name: "pasted.png".to_owned(),
            size: 10,
            content_type: "image/png".to_owned(),
        })),
        &app,
    );
    // Not on disk: nothing to read, no preview.
    assert!(state.take_read_request().is_none());
    let texts = page_texts(&app, &state);
    for expected in [
        banners::NO_PREVIEW,
        banners::NAME_LABEL,
        banners::CANCEL,
        banners::UPLOAD,
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "{expected:?} in {texts:?}"
        );
    }
    // The button that opens the form is gone while it is open.
    assert!(!texts.iter().any(|text| text == banners::UPLOAD_BANNER));
}

/// The loads asked for, none answered.
#[derive(Default)]
struct Recorder {
    restricted: std::sync::Mutex<Vec<(url::Url, RestrictedKind)>>,
}

impl ImageLoader for Recorder {
    fn load(&self, _url: url::Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(std::future::pending())
    }

    fn load_restricted(
        &self,
        url: url::Url,
        kind: RestrictedKind,
    ) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
        self.restricted
            .lock()
            .expect("restricted")
            .push((url, kind));
        Box::pin(std::future::pending())
    }
}

/// One round of the shell's `request_images` for the banners: the ordinary set, then
/// [`media::banners_to_request`] through the still and the animation retention.
fn request_as_the_shell(
    app: &App,
    local: &mut flaxative_ui::Local,
) -> (Vec<url::Url>, Option<url::Url>) {
    let model = flaxative_ui::screens::main::model_with(app, &local.member_list);
    let (still, animated) = media::wanted(&model, app, local);
    let _ = local
        .media
        .images
        .request_all(still.iter().chain(&animated));
    let (banners, animation) = media::banners_to_request(&model, app, local);
    let _ = media::request_banners(&mut local.media.images, &banners);
    let _ = media::request_banner_animation(&mut local.media.images, animation.as_ref());
    (banners, animation)
}

#[test]
fn the_tab_and_the_member_list_keep_each_others_banners_and_the_one_animation() {
    // Merge of Tasks 27 and 31: the hovered tab picture's animation was asked for apart from
    // the member list row's, whose retention dropped it on every request (loaded again and
    // again); the tab's still pictures and the member list's share the one still retention.
    use common::cosmetics::{AURORA, TIDE, still_1x};
    let frame = ready_wearing(
        true,
        Permissions::CREATE_EXPRESSIONS,
        &[(common::ADA, AURORA), (ME, TIDE)],
    );
    let mut app = app_from_ready(true, &frame);
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    banners_open(&mut app);
    let recorder = Arc::new(Recorder::default());
    let mut local = flaxative_ui::Local::default();
    local.media.images = Images::new(recorder.clone());

    let (tab_still, _) = banners::wanted(&app, &local.media);
    assert_eq!(tab_still.len(), 3);
    let (banners_asked, animation) = request_as_the_shell(&app, &mut local);
    assert_eq!(animation, None);
    // The tab's three first, then the member list's.
    assert_eq!(banners_asked[..3], tab_still[..]);
    for url in [still_1x(AURORA), still_1x(TIDE)] {
        assert!(banners_asked.contains(&url), "{url} in {banners_asked:?}");
    }
    assert!(banners_asked.len() <= media::MAX_STILL_BANNERS);

    // Fireflies hovered: its animation is the one asked for, once, over several rounds, and
    // nobody's still picture is dropped meanwhile.
    local.media.hover(Hovered::Nameplate(FIREFLIES));
    for _ in 0..3 {
        let (again, animation) = request_as_the_shell(&app, &mut local);
        assert_eq!(again, banners_asked);
        let animation = animation.expect("the hovered tab picture's animation");
        assert!(local.media.images.is_animated_banner(&animation));
    }
    let asked = recorder.restricted.lock().expect("restricted").clone();
    let animations: Vec<_> = asked
        .iter()
        .filter(|(_, kind)| *kind == RestrictedKind::NameplateAnimated)
        .collect();
    assert_eq!(animations.len(), 1, "{animations:?}");
    for url in &banners_asked {
        let times = asked
            .iter()
            .filter(|(asked, kind)| asked == url && *kind == RestrictedKind::NameplateStill)
            .count();
        assert_eq!(times, 1, "{url} asked for {times} times");
    }

    // The hover leaves the tab for ada's member-list row: hers plays instead, the tab's is
    // dropped (one animation at a time).
    let tab_animation = animations[0].0.clone();
    local.media.unhover(Hovered::Nameplate(FIREFLIES));
    local
        .media
        .hover(Hovered::MemberRow(Snowflake(common::ADA)));
    // Once the pointer has rested on her row (UI review finding 4).
    local.media.elapsed += media::BANNER_DWELL;
    let (_, animation) = request_as_the_shell(&app, &mut local);
    let animation = animation.expect("ada's row's animation");
    assert_ne!(animation, tab_animation);
    assert!(local.media.images.is_animated_banner(&animation));
    let _ = request_as_the_shell(&app, &mut local);
    assert!(!local.media.images.is_animated_banner(&tab_animation));
}

/// The one-animation rule with the cosmetics picker's preview (Charles, 2026-11-27: it plays
/// without a hover): a hovered tab picture's animation first (only the drawn tab can be
/// hovered, over the main screen and its sheet), then the open picker's preview, then a
/// hovered member list row's; one decoded at a time, the others dropped.
#[test]
fn a_hovered_tab_picture_then_the_pickers_preview_then_the_member_list() {
    use common::cosmetics::AURORA;
    use flaxative_ui::screens::main::modals::community_profile;
    use fluxer_proto::models::CosmeticsCatalogue;
    const CATALOGUE: &str = include_str!("../../../fixtures/cosmetics/catalogue.json");
    // ada wears an animated banner of Forked's (any `a_` asset: the member key carries it).
    let frame = ready_wearing(
        true,
        Permissions::CREATE_EXPRESSIONS,
        &[(common::ADA, (LANTERNS.0, "a_0badf00d")), (ME, AURORA)],
    );
    let mut app = app_from_ready(true, &frame);
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    banners_open(&mut app);
    let catalogue: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    let mut local = flaxative_ui::Local::default();
    local.media.images = Images::new(Arc::new(Recorder::default()));

    // ada's row hovered and rested on: hers plays.
    local
        .media
        .hover(Hovered::MemberRow(Snowflake(common::ADA)));
    local.media.elapsed += media::BANNER_DWELL;
    let (_, hers) = request_as_the_shell(&app, &mut local);
    let hers = hers.expect("ada's row's animation");

    // The sheet opens, charlie wearing Aurora: its preview is the one, hers dropped.
    community_profile::open_on(
        &mut local.account.community_profile,
        &[UserAction::OpenCosmeticsPicker(GUILD)],
    );
    let (_, preview) = request_as_the_shell(&app, &mut local);
    let preview = preview.expect("the preview's animation");
    assert_ne!(preview, hers);
    assert!(local.media.images.is_animated_banner(&preview));
    assert!(!local.media.images.is_animated_banner(&hers));

    // A tab picture hovered: its animation instead, the preview's dropped.
    local.media.hover(Hovered::Nameplate(FIREFLIES));
    let (_, tab) = request_as_the_shell(&app, &mut local);
    let tab = tab.expect("the tab picture's animation");
    assert_ne!(tab, preview);
    assert!(local.media.images.is_animated_banner(&tab));
    assert!(!local.media.images.is_animated_banner(&preview));

    // The pointer leaves it: the preview again.
    local.media.unhover(Hovered::Nameplate(FIREFLIES));
    let (_, again) = request_as_the_shell(&app, &mut local);
    assert_eq!(again, Some(preview));
    assert!(!local.media.images.is_animated_banner(&tab));
}

/// Reads no sound file.
struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>>
    {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}

/// UI review finding 3: in the shell, pointing at a tab picture after the animation clock has
/// stood still plays its animation from the first frame, and the time the animation takes to
/// load is not played through: the hover is stamped with the window's clock read then, and
/// the tab's picture starts when the animation arrived, as the member list's does.
#[test]
fn a_tab_picture_hovered_after_an_idle_clock_plays_from_frame_0() {
    use flaxative_ui::UiMessage;
    use flaxative_ui::app::{Services, TestDaemon};
    use flaxative_ui::images::Picture;
    use flaxative_ui::screens::entity_settings::guild as settings;
    use flaxative_ui::shell::WindowSystem;
    use iced::widget::image::Handle;
    use std::time::Instant;

    // A second per frame, three frames: no frame boundary is near the times read below.
    const SLOW: Duration = Duration::from_secs(1);
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let (_snapshots, snapshots) = tokio::sync::watch::channel(flaxative_ui::testing::solo(app));
    let (events, _events) = tokio::sync::mpsc::channel(256);
    let mut services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    services.images = Some(Arc::new(Recorder::default()));
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);

    // The last frame of the clock, then five idle minutes (and a half period) without one.
    daemon.update(UiMessage::Tick(Instant::now()));
    daemon.advance_clock(Duration::from_millis(301_500));
    daemon.update(UiMessage::GuildSettings(settings::Message::Banners(
        Message::Hover(FIREFLIES, true),
    )));
    let (_, animation) = banners::wanted(daemon.app(), &daemon.local().media);
    let animation = animation.expect("the hovered picture's animation");
    // It takes 1.2 s to arrive.
    daemon.advance_clock(Duration::from_millis(1_200));
    let handles: Vec<Handle> = [10u8, 20, 30]
        .into_iter()
        .map(|shade| {
            Handle::from_rgba(
                320,
                64,
                solid(320, 64, [shade, shade, shade, 255]).into_raw(),
            )
        })
        .collect();
    daemon.update(UiMessage::Images(flaxative_ui::images::Message::Loaded {
        load_id: daemon.local().media.images.loading_id(&animation).expect("load in flight"),
        url: animation,
        result: Ok(Picture::Animated {
            frames: handles
                .iter()
                .map(|handle| (handle.clone(), SLOW))
                .collect(),
            period: SLOW * 3,
        }),
    }));
    let drawn = |daemon: &TestDaemon| {
        let page = banners::model(daemon.app(), GUILD).expect("the tab");
        let row = page
            .tab
            .rows
            .iter()
            .find(|row| row.id == FIREFLIES)
            .expect("listed")
            .clone();
        banners::picture(daemon.app(), &daemon.local().media, &row).map(|handle| handle.id())
    };
    // The clock starts again: the first frame drawn is the animation's first.
    daemon.update(UiMessage::Tick(Instant::now()));
    assert_eq!(drawn(&daemon), Some(handles[0].id()));
    // And it goes on from there.
    daemon.advance_clock(Duration::from_millis(1_200));
    daemon.update(UiMessage::Tick(Instant::now()));
    assert_eq!(drawn(&daemon), Some(handles[1].id()));
}

/// A PNG whose header says `width` × `height` and whose picture data is missing: what a
/// small file declaring a huge picture looks like to the decoder.
fn png_declaring(width: u32, height: u32) -> Vec<u8> {
    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut chunk = b"IHDR".to_vec();
    chunk.extend(width.to_be_bytes());
    chunk.extend(height.to_be_bytes());
    // 8-bit RGBA, deflate, no filter, no interlace.
    chunk.extend([8, 6, 0, 0, 0]);
    png.extend(13u32.to_be_bytes());
    png.extend(&chunk);
    png.extend(crc(&chunk).to_be_bytes());
    let mut idat = b"IDAT".to_vec();
    idat.extend([0x78, 0x9c, 0x63, 0x00, 0x00]);
    png.extend(5u32.to_be_bytes());
    png.extend(&idat);
    png.extend(crc(&idat).to_be_bytes());
    png
}

/// UI review finding 9: the preview is decoded with limits: a small file declaring a picture
/// of 11000 × 11000 has none (no gigabyte decoded), and an ordinary one has its 5:1 cut.
#[test]
fn the_preview_is_decoded_with_limits() {
    let huge = png_declaring(11_000, 11_000);
    assert!(huge.len() < 100);
    let started = std::time::Instant::now();
    assert_eq!(banners::decode_preview(&huge), None);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(solid(500, 100, [1, 2, 3, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("a PNG");
    match banners::decode_preview(&png).expect("a preview") {
        iced::widget::image::Handle::Rgba { width, height, .. } => {
            assert_eq!((width, height), (CROP_WIDTH, CROP_HEIGHT));
        }
        other => panic!("not a cut picture: {other:?}"),
    }
    assert_eq!(banners::decode_preview(b"not a picture"), None);
    // A real picture wider than the decoder's limit has none either.
    let mut wide = Vec::new();
    image::DynamicImage::ImageRgba8(solid(4_200, 40, [1, 2, 3, 255]))
        .write_to(
            &mut std::io::Cursor::new(&mut wide),
            image::ImageFormat::Png,
        )
        .expect("a PNG");
    assert_eq!(banners::decode_preview(&wide), None);
}

/// UI review finding 8: the picked file's type and size are checked when it is picked: a
/// file too large, or of a type the server refuses, says so in place of the preview at once,
/// is not read, and cannot be uploaded; the note "no preview" is only for a file that is
/// allowed but could not be decoded.
#[test]
fn a_refused_file_says_so_when_picked() {
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let pick = |state: &mut banners::State, size: u64, content_type: &str| {
        banners::update(state, Message::Upload, &app);
        banners::update(
            state,
            Message::Picked(Some(FileRef {
                id: 9,
                source: FileSource::Path("/pictures/big.png".into()),
                name: "big.png".to_owned(),
                size,
                content_type: content_type.to_owned(),
            })),
            &app,
        );
    };
    let mut state = banners::State::default();
    pick(&mut state, 6 * 1024 * 1024, "image/png");
    assert_eq!(state.take_read_request(), None, "not read");
    let form = state.upload.as_ref().expect("the form");
    assert_eq!(
        form.refused.as_deref(),
        Some("Banner file is too large. Choose a file smaller than 4MB.")
    );
    assert!(!form.reading);
    assert!(banners::update(&mut state, Message::Submit, &app).is_empty());

    let mut state = banners::State::default();
    pick(&mut state, 2_000, "image/svg+xml");
    assert_eq!(state.take_read_request(), None);
    assert_eq!(
        state
            .upload
            .as_ref()
            .and_then(|form| form.refused.as_deref()),
        Some(flaxative_core::chat::dms::INVALID_IMAGE_MESSAGE)
    );
    assert!(banners::update(&mut state, Message::Submit, &app).is_empty());

    // Allowed: read, no refusal.
    let mut state = banners::State::default();
    pick(&mut state, 2_000, "image/png");
    assert!(state.take_read_request().is_some());
    assert_eq!(
        state.upload.as_ref().and_then(|form| form.refused.clone()),
        None
    );
}

/// Opens no dialog; records the filters asked for.
#[derive(Default)]
struct FilterRecorder {
    filters: std::sync::Mutex<Vec<Option<flaxative_ui::files::FileFilter>>>,
}

impl flaxative_ui::files::Dialogs for FilterRecorder {
    fn pick_files(
        &self,
        _multiple: bool,
    ) -> BoxFuture<'static, Vec<flaxative_ui::files::PickedFile>> {
        self.filters.lock().expect("filters").push(None);
        Box::pin(std::future::pending())
    }

    fn pick_filtered(
        &self,
        _multiple: bool,
        filter: flaxative_ui::files::FileFilter,
    ) -> BoxFuture<'static, Vec<flaxative_ui::files::PickedFile>> {
        self.filters.lock().expect("filters").push(Some(filter));
        Box::pin(std::future::pending())
    }

    fn save_file(&self, _suggested: String) -> BoxFuture<'static, flaxative_ui::files::SaveTarget> {
        Box::pin(std::future::pending())
    }
}

/// Names no file.
struct NoLocalFiles;

impl flaxative_ui::files::LocalFiles for NoLocalFiles {
    fn describe(&self, _paths: Vec<std::path::PathBuf>) -> BoxFuture<'static, Vec<FileRef>> {
        Box::pin(async { Vec::new() })
    }

    fn keep_pasted(&self, _png: flaxative_ui::files::PngBytes) -> FileRef {
        unreachable!("nothing is pasted")
    }
}

/// UI review finding 8: "Upload banner" opens the dialog with an image filter: the types a
/// banner may have.
#[test]
fn upload_banner_opens_the_dialog_with_an_image_filter() {
    use flaxative_ui::UiMessage;
    use flaxative_ui::app::{Services, TestDaemon};
    use flaxative_ui::screens::entity_settings::guild as settings;
    use flaxative_ui::shell::WindowSystem;
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let (_snapshots, snapshots) = tokio::sync::watch::channel(flaxative_ui::testing::solo(app));
    let (events, _events) = tokio::sync::mpsc::channel(256);
    let dialogs = Arc::new(FilterRecorder::default());
    let mut services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    services.dialogs = Some(dialogs.clone());
    services.local_files = Some(Arc::new(NoLocalFiles));
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
    daemon.update(UiMessage::GuildSettings(settings::Message::Banners(
        Message::Upload,
    )));
    let filters = dialogs.filters.lock().expect("filters").clone();
    assert_eq!(filters, vec![Some(banners::IMAGE_FILTER)]);
    for extension in ["png", "apng", "jpg", "jpeg", "webp", "gif"] {
        assert!(
            banners::IMAGE_FILTER.extensions.contains(&extension),
            "{extension}"
        );
    }
}

/// UI review finding 5: cancelling the upload form or a rename forgets the tab's refusal in
/// the store (`DismissCosmeticsErrors`), so it does not stay under "Upload banner".
#[test]
fn cancelling_the_form_dismisses_the_refusal() {
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    let dismiss = debug(&vec![UserAction::DismissCosmeticsErrors { guild: GUILD }]);
    let mut state = banners::State::default();
    banners::update(&mut state, Message::Upload, &app);
    assert_eq!(
        debug(&banners::update(&mut state, Message::CancelUpload, &app)),
        dismiss
    );
    banners::update(&mut state, Message::Rename(FIREFLIES), &app);
    assert!(state.renaming.is_some());
    assert_eq!(
        debug(&banners::update(&mut state, Message::CancelRename, &app)),
        dismiss
    );
}

/// UI review finding 13: the user loses the permission while the Banners tab is open (the
/// tab leaves the sidebar): the settings move to the first tab left (the store's
/// `keep_open`), and the tab's form goes, not to come back with the permission.
#[test]
fn losing_the_permission_leaves_the_banners_tab() {
    use flaxative_ui::screens::entity_settings::guild;
    let mut app = app_with(
        true,
        Permissions::CREATE_EXPRESSIONS | Permissions::MANAGE_GUILD,
    );
    banners_open(&mut app);
    let mut state = guild::State::default();
    assert!(state.sync(&app).is_empty());
    banners::update(&mut state.banners, Message::Upload, &app);
    assert!(state.banners.take_pick_request());
    banners::update(
        &mut state.banners,
        Message::Picked(Some(FileRef {
            id: 3,
            source: FileSource::Path("/pictures/a.png".into()),
            name: "a.png".to_owned(),
            size: 100,
            content_type: "image/png".to_owned(),
        })),
        &app,
    );
    assert!(state.banners.upload.is_some());
    // The permission goes while the tab is open: the Moderators role loses it.
    let mut lost = app.clone();
    let frame = ready_with(true, Permissions::MANAGE_GUILD);
    let role = frame["d"]["guilds"]
        .as_array()
        .expect("guilds")
        .iter()
        .find(|guild| guild["id"] == json!(GUILD.0.to_string()))
        .and_then(|guild| {
            guild["roles"]
                .as_array()
                .expect("roles")
                .iter()
                .find(|role| role["id"] == json!(MODERATORS))
                .cloned()
        })
        .expect("Moderators");
    lost.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch(
            "GUILD_ROLE_UPDATE",
            json!({"guild_id": GUILD.0.to_string(), "role": role}),
        )
        .expect("role update"),
    ));
    assert_eq!(banners::model(&lost, GUILD), None);
    // The store moves the settings to the first tab left (no blank "Banners" page), and
    // the tab's form goes with it.
    assert_eq!(
        lost.admin.guild_settings.as_ref().map(|open| open.tab),
        Some(GuildTab::Overview)
    );
    assert!(state.sync(&lost).is_empty());
    assert!(state.banners.upload.is_none());
    // The permission back: no form comes back with it.
    assert!(state.sync(&app).is_empty());
    assert!(state.banners.upload.is_none());
}

/// The store's (and the page's) clock at `ms` past 2026-11-27T12:00:00Z.
fn clock_at(app: &mut App, ms: i64) {
    let at = fluxer_proto::Timestamp::from_unix_millis(1_795_780_800_000 + ms).expect("time");
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(at));
}

/// A refused upload with a 429 says how long to wait, counted from the refusal; "Upload"
/// stays enabled (the server judges), and a 429 without a wait says the sentence of before.
#[test]
fn a_rate_limited_upload_says_how_long() {
    let mut app = app_with(true, Permissions::CREATE_EXPRESSIONS);
    banners_open(&mut app);
    clock_at(&mut app, 0);
    let mut state = banners::State::default();
    let file = FileRef {
        id: 12,
        source: FileSource::Path("/pictures/x.png".into()),
        name: "x.png".to_owned(),
        size: 400,
        content_type: "image/png".to_owned(),
    };
    banners::update(&mut state, Message::Picked(Some(file)), &app);
    banners::update(&mut state, Message::Name("Harbour".to_owned()), &app);
    let actions = banners::update(&mut state, Message::Submit, &app);
    let effects = app.apply(CoreEvent::User(actions.into_iter().next().expect("one")));
    app.apply(CoreEvent::EffectFailed {
        id: write_request(&effects),
        error: CoreError::RateLimited {
            retry_after: Duration::from_secs(357),
        },
    });
    let six = "You're doing that too often. Try again in 6 minutes.";
    let page = banners::model(&app, GUILD).expect("the tab");
    assert_eq!(page.error.as_deref(), Some(six));
    assert!(!page.busy, "Upload stays enabled");
    {
        banners::sync(&mut state, &app);
        assert!(page_texts(&app, &state).iter().any(|text| text == six));
    }
    clock_at(&mut app, 300_000);
    assert_eq!(
        banners::model(&app, GUILD).and_then(|page| page.error),
        Some("You're doing that too often. Try again in 57 seconds.".to_owned())
    );
    clock_at(&mut app, 400_000);
    assert_eq!(
        banners::model(&app, GUILD).and_then(|page| page.error),
        Some(flaxative_ui::screens::main::cosmetics_picker::RATE_LIMIT_OVER.to_owned())
    );

    // Sent again (the button is the server's to refuse), and refused without a wait.
    banners::sync(&mut state, &app);
    let actions = banners::update(&mut state, Message::Submit, &app);
    assert_eq!(actions.len(), 1);
    let effects = app.apply(CoreEvent::User(actions.into_iter().next().expect("one")));
    app.apply(CoreEvent::EffectFailed {
        id: write_request(&effects),
        error: CoreError::RateLimited {
            retry_after: Duration::ZERO,
        },
    });
    assert_eq!(
        banners::model(&app, GUILD).and_then(|page| page.error),
        Some(banners::RATE_LIMITED_ERROR.to_owned())
    );
}
