//! Entity images on the main screen: which URLs the screen asks for, when the animated
//! variant is among them (the original's rules, `screens::main::media`), and what an avatar
//! draws while loading, once loaded and after a failure.

use std::sync::Arc;
use std::time::Duration;

use flaxative_core::profiles::PROFILE_TTL;
use flaxative_core::selectors::DmAvatar;
use flaxative_core::{ApiResult, Avatar, CoreEvent, Effect};
use flaxative_ui::Local;
use flaxative_ui::images::{ImageError, ImageLoader, Images, LoadedImage};
use flaxative_ui::screens::main::{self, media};
use flaxative_ui::widgets::avatar;
use fluxer_proto::Snowflake;
use iced::futures::future::BoxFuture;
use url::Url;

mod common;
use common::{ADA, BOB, CHARLIE, GUILD, app_with_history, dispatch, load_fixture_images};

const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");
const MEDIA: &str = "https://fluxer.forked.io/media";

fn app() -> flaxative_core::App {
    let mut app = app_with_history(Vec::new());
    app.apply(CoreEvent::Gateway(dispatch(MEMBER_LIST)));
    app
}

fn wanted(app: &flaxative_core::App, local: &Local) -> (Vec<String>, Vec<String>) {
    let model = main::model_with(app, &local.member_list);
    let (still, animated) = media::wanted(&model, app, local);
    let strings = |urls: Vec<Url>| urls.into_iter().map(String::from).collect();
    (strings(still), strings(animated))
}

#[test]
fn the_screen_asks_for_icons_banner_and_avatars_still() {
    let app = app();
    let (still, animated) = wanted(&app, &Local::default());
    for url in [
        // The guild's `a_` icon, as a still image while not hovered.
        format!("{MEDIA}/icons/{}/8e1f2d3c4b5a6978.webp?size=160", GUILD.0),
        // The guild banner (`getGuildBannerURL`: 480).
        format!("{MEDIA}/banners/{}/4c2e8a1b9d0f3e57.webp?size=480", GUILD.0),
        // The user area: the signed-in user's `a_` avatar, still.
        format!("{MEDIA}/avatars/{CHARLIE}/6d0f3b1e2c4a5978.webp?size=160"),
        // The member list: ada's static avatar.
        format!("{MEDIA}/avatars/{ADA}/2b7c9e1f0a3d4c56.webp?size=160"),
    ] {
        assert!(still.contains(&url), "{url} not in {still:#?}");
    }
    // The banner is static; nothing else plays without a hover.
    assert_eq!(animated, Vec::<String>::new());
    // bob has no avatar: no URL for him, a default avatar instead.
    assert!(!still.iter().any(|url| url.contains(&BOB.to_string())));
}

#[test]
fn hovering_asks_for_the_animated_variant_of_that_one_thing() {
    let app = app();
    let mut local = Local::default();

    local.media.hover(media::Hovered::Guild(GUILD));
    let (_, animated) = wanted(&app, &local);
    assert_eq!(
        animated,
        [format!(
            "{MEDIA}/icons/{}/a_8e1f2d3c4b5a6978.webp?size=160&animated=true",
            GUILD.0
        )]
    );

    local.media.hover(media::Hovered::UserArea);
    let (_, animated) = wanted(&app, &local);
    assert_eq!(
        animated,
        [format!(
            "{MEDIA}/avatars/{CHARLIE}/a_6d0f3b1e2c4a5978.webp?size=160&animated=true"
        )]
    );

    // ada's avatar is not animated: hovering her changes nothing.
    local.media.hover(media::Hovered::Member(Snowflake(ADA)));
    assert_eq!(wanted(&app, &local).1, Vec::<String>::new());

    local.media.unhover(media::Hovered::Member(Snowflake(ADA)));
    assert_eq!(local.media.hovered, None);
}

/// #16: the badges of a profile fetched while its popout is closed (the hover preload) are
/// asked for at once, and no longer once its cached answer expires.
#[test]
fn a_preloaded_profiles_badges_are_asked_for_before_it_opens() {
    let mut app = app();
    let local = Local::default();
    let badge = "https://fluxer.forked.io/badges/0123456789abcdef.webp".to_owned();
    assert!(!wanted(&app, &local).0.contains(&badge));

    let effects = app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(ADA),
        guild_id: Some(GUILD),
        profile: Box::new(serde_json::from_str(PROFILE).expect("user_profile.json")),
    }));
    assert!(app.profiles.open.is_none());
    assert!(wanted(&app, &local).0.contains(&badge));

    let expiry = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == PROFILE_TTL => Some(*id),
            _ => None,
        })
        .expect("an expiry timer");
    app.apply(CoreEvent::Timer(expiry));
    assert!(!wanted(&app, &local).0.contains(&badge));
}

#[test]
fn the_dm_list_shows_the_other_users_avatar() {
    let mut app = app();
    app.apply(CoreEvent::User(flaxative_core::UserAction::SelectGuild(
        None,
    )));
    let model = main::model(&app);
    let dm = model
        .sidebar
        .dms
        .iter()
        .flatten()
        .map(|row| row.avatar.clone())
        .next()
        .expect("a DM row");
    let DmAvatar::User(avatar) = dm else {
        panic!("a one-to-one DM");
    };
    let Avatar::Remote(image) = avatar else {
        panic!("ada has an avatar");
    };
    // The store's DM rows ask for the 32 px avatar at the size the media proxy snaps it to.
    assert_eq!(
        image.still.as_str(),
        format!("{MEDIA}/avatars/{ADA}/2b7c9e1f0a3d4c56.webp?size=128")
    );
    // Group DM colours follow `getGroupDMAccentColor` (Java-style hash of the id, mod 8).
    assert_eq!(main::group_dm_color(Snowflake(0)), 0x0025_63eb);
}

struct Failing;

impl ImageLoader for Failing {
    fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(async { Err(ImageError("404".to_owned())) })
    }
}

/// While loading and after a failure an avatar is the placeholder disc, never the default
/// avatar (`BaseAvatar.tsx`: the skeleton stays); once loaded it is the picture; a hovered
/// animation shows the frame of the hover's clock.
#[test]
fn avatar_placeholder_loaded_and_animated() {
    let app = app();
    let me = media::user_avatar(&app, Snowflake(CHARLIE), None);
    let Avatar::Remote(image) = &me else {
        panic!("charlie has an avatar");
    };

    let mut state = media::State::default();
    state.images = Images::new(Arc::new(Failing));
    assert!(matches!(
        state.avatar(&me, media::Animate::No),
        avatar::Source::Placeholder
    ));
    let _ = state.images.request(&image.still);
    state.images.update(flaxative_ui::images::Message::Loaded {
        load_id: state.images.loading_id(&image.still).expect("load in flight"),
        url: image.still.clone(),
        result: Err(ImageError("404".to_owned())),
    });
    assert!(matches!(
        state.avatar(&me, media::Animate::No),
        avatar::Source::Placeholder
    ));

    // Loaded (the devserver's pictures): the still one, and the animation while hovered.
    let mut local = Local::default();
    local.media.hover(media::Hovered::UserArea);
    load_fixture_images(&app, &mut local);
    let still = match local.media.avatar(&me, media::Animate::No) {
        avatar::Source::Image(handle) => handle,
        other => panic!("expected the picture, got {other:?}"),
    };
    let frame = |local: &Local| match local.media.avatar(&me, media::Animate::Hovered) {
        avatar::Source::AnimatedImage(handle) => handle.id(),
        other => panic!("expected a frame, got {other:?}"),
    };
    let first = frame(&local);
    assert_ne!(first, still.id(), "the animation, not the still image");
    local.media.elapsed =
        Duration::from_millis(u64::from(fluxer_devserver::images::FRAME_DELAY_MS) + 1);
    assert_ne!(frame(&local), first, "the next frame");

    // A user without an avatar gets the bundled default.
    let bob = media::user_avatar(&app, Snowflake(BOB), None);
    assert!(matches!(
        local.media.avatar(&bob, media::Animate::No),
        avatar::Source::Default(_)
    ));
}
