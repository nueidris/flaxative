//! A server with member cosmetics and members wearing name fonts (member cosmetics plan
//! Task 29), for `member_list_fonts.rs` and the screenshot scenes: the store logged in on
//! the devserver's first world (no request is ever sent, and nothing names the live
//! instance), its member list with fonts on the members named, and the fixture fonts loaded
//! into a `LoadedFonts` as a running client loads them.

use std::sync::Arc;

use flaxative_core::selectors::cosmetics::RowFont;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::images::{FontBytes, FontMetrics};
use flaxative_ui::screens::main;
use fluxer_proto::{Message, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

use super::{GENERAL, GUILD, LOGIN_OK, READY, WELL_KNOWN, dispatch, user};

const MEMBER_LIST: &str =
    include_str!("../../../../fixtures/gateway/guild_member_list_update.json");
/// The fixture fonts (`fixtures/fonts/README.md`): OFL fonts cut to Basic Latin.
pub const SANS: &[u8] = include_bytes!("../../../../fixtures/fonts/cosmetics-sans.ttf");
pub const SERIF: &[u8] = include_bytes!("../../../../fixtures/fonts/cosmetics-serif.otf");
/// The catalogue's two fonts (`fixtures/cosmetics/catalogue.json`).
pub const COSMETICS_SANS: u64 = 1_560_000_000_000_000_201;
pub const COSMETICS_SERIF: u64 = 1_560_000_000_000_000_202;
/// The media host of the devserver's first world, as the core tests use it.
pub const MEDIA: &str = "http://127.0.0.2:4568/media";

/// The discovery document of the devserver's first world (its media on a second local
/// origin), saying `features.member_cosmetics`.
fn well_known() -> Value {
    let text = WELL_KNOWN
        .replace("https://fluxer.forked.io/media", MEDIA)
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(true);
    document
}

/// Logged in on a server with member cosmetics (discovery and `READY` say so), #general of
/// "Forked" open with `history`.
pub fn cosmetics_app(history: Vec<Message>) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("http://127.0.0.1:4567/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(well_known()).expect("discovery document"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let mut ready: Value = serde_json::from_str(READY).expect("ready fixture");
    ready["d"]["gateway_features"] = json!(["presence_activities", "member_cosmetics"]);
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    assert!(app.cosmetics_supported(), "the server has member cosmetics");
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        // The REST API answers newest first.
        before: None,
        items: history.into_iter().rev().collect(),
    }));
    app
}

/// A member's `cosmetics` wearing the name font `id` of `family` (a TrueType file).
pub fn name_font_json(id: u64, family: &str) -> Value {
    json!({"nameplate": null, "name_font": {
        "id": id.to_string(), "asset": format!("0a0b0c{:02x}", id % 256), "format": "ttf",
        "family": family,
    }})
}

/// The fixture's member list of #general (charlie, ada, relay) with `cosmetics` on the
/// members named by user id, and `nicks` given to them.
pub fn member_list_with(app: &mut App, cosmetics: &[(u64, Value)], nicks: &[(u64, &str)]) {
    let mut frame: Value = serde_json::from_str(MEMBER_LIST).expect("member list fixture");
    let items = frame["d"]["ops"][0]["items"].as_array_mut().expect("items");
    for item in items.iter_mut() {
        let Some(id) = item["member"]["user"]["id"].as_str().map(str::to_owned) else {
            continue;
        };
        if let Some((_, worn)) = cosmetics.iter().find(|(user, _)| user.to_string() == id) {
            item["member"]["cosmetics"] = worn.clone();
        }
        if let Some((_, nick)) = nicks.iter().find(|(user, _)| user.to_string() == id) {
            item["member"]["nick"] = json!(nick);
        }
    }
    let updates: Vec<Value> = items
        .iter()
        .filter(|item| {
            nicks
                .iter()
                .any(|(user, _)| item["member"]["user"]["id"] == json!(user.to_string()))
        })
        .map(|item| {
            let mut member = item["member"].clone();
            member["guild_id"] = json!(GUILD.0.to_string());
            member
        })
        .collect();
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    // The name shown is the store's member's: a nickname comes as a member update.
    for member in updates {
        let event = fluxer_proto::GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", member)
            .expect("a member update");
        app.apply(CoreEvent::Gateway(event));
    }
}

/// What the font rules measured of a face of `family`.
pub fn metrics(family: &str) -> FontMetrics {
    FontMetrics {
        family: family.to_owned(),
        w_advance_16px: 12.0,
        x_height_ratio: 0.5,
    }
}

/// The font `user`'s member-list row wears.
pub fn row_font_of(app: &App, user: u64) -> RowFont {
    main::model(app)
        .members
        .iter()
        .flat_map(|members| members.members())
        .find(|row| row.user_id == Snowflake(user))
        .and_then(|row| row.cosmetics.clone())
        .and_then(|c| c.font)
        .unwrap_or_else(|| panic!("{user}'s row wears no font"))
}

/// The fixture font `file` as the loader hands it out, its face registering under `family`
/// (told apart from the other fixture by a hash of its first bytes and length).
pub fn fixture_bytes(file: &'static [u8], family: &str) -> FontBytes {
    let mut hash = [0u8; 32];
    for (at, byte) in file.iter().take(32).enumerate() {
        hash[at] = *byte;
    }
    hash[31] = u8::try_from(file.len() % 251).unwrap_or(0);
    FontBytes {
        bytes: Arc::from(file),
        hash,
        metrics: metrics(family),
    }
}

/// `user`'s font arrives as `file`, whose face registers under `family`, and is loaded as a
/// running client loads it (`flaxative_ui::testing::load_name_font`), and the names the screen
/// then has checked in it pass (`flaxative_ui::testing::pass_wanted_names`). Returns whether it
/// is used.
pub fn load_font(
    app: &App,
    local: &mut flaxative_ui::Local,
    user: u64,
    file: &'static [u8],
    family: &str,
) -> bool {
    let row = row_font_of(app, user);
    let used =
        flaxative_ui::testing::load_name_font(&mut local.fonts, &row, fixture_bytes(file, family));
    flaxative_ui::testing::pass_wanted_names(app, local);
    used
}

/// A loader whose loads never finish: the driver says how each ends ([`load_every_font`]).
pub struct PendingLoader;

impl flaxative_ui::images::ImageLoader for PendingLoader {
    fn load(
        &self,
        _url: Url,
    ) -> iced::futures::future::BoxFuture<
        'static,
        Result<flaxative_ui::images::LoadedImage, flaxative_ui::images::ImageError>,
    > {
        Box::pin(std::future::pending())
    }
}

/// A `Local` whose image loads stay in flight until the test ends them ([`PendingLoader`]).
pub fn pending_local() -> flaxative_ui::Local {
    let mut local = flaxative_ui::Local::default();
    local.media.images = flaxative_ui::images::Images::new(Arc::new(PendingLoader));
    local
}

/// The bytes the loader hands out for `font`: told apart by its URL, its face registering
/// under the family the row names.
pub fn bytes_for(font: &RowFont) -> FontBytes {
    use std::hash::{Hash, Hasher};
    let mut hash = [0u8; 32];
    for (index, chunk) in hash.chunks_mut(8).enumerate() {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (index, font.url.as_str()).hash(&mut hasher);
        chunk.copy_from_slice(&hasher.finish().to_le_bytes());
    }
    FontBytes {
        bytes: Arc::from(vec![0u8; 1024]),
        hash,
        metrics: metrics(&font.family),
    }
}

/// The fonts the screen asks for in one frame, as the shell asks for them
/// (`media::fonts_to_request`).
pub fn fonts_asked_now(app: &App, local: &flaxative_ui::Local) -> Vec<RowFont> {
    main::media::fonts_to_request(&main::model_with(app, &local.member_list), app, local)
}

/// Frames of a running client until nothing more is asked for: each frame the fonts the
/// screen asks for ([`fonts_asked_now`]) are fetched through `local`'s images
/// ([`pending_local`]), arrive ([`bytes_for`]), are registered by iced, and the names the
/// screen then has checked in them pass. Returns every font URL fetched, in order, and the
/// most asked for in one frame.
pub fn load_every_font(app: &App, local: &mut flaxative_ui::Local) -> (Vec<Url>, usize) {
    use flaxative_ui::cosmetic_fonts::Message as FontMessage;
    use flaxative_ui::images::{Message as ImageMessage, RestrictedKind};
    let mut fetched = Vec::new();
    let mut most = 0;
    for _ in 0..10_000 {
        let batch = fonts_asked_now(app, local);
        if batch.is_empty() {
            break;
        }
        most = most.max(batch.len());
        for font in &batch {
            local.fonts.asked(font);
            let _ = local
                .media
                .images
                .request_restricted(&font.url, RestrictedKind::Font);
            fetched.push(font.url.clone());
        }
        for font in &batch {
            let bytes = bytes_for(font);
            local.media.images.update(ImageMessage::FontLoaded {
                load_id: local.media.images.loading_id(&font.url).expect("load in flight"),
                url: font.url.clone(),
                result: Ok(bytes.clone()),
            });
            let hash = bytes.hash;
            if local.fonts.arrived(&font.url, bytes).is_some() {
                local
                    .fonts
                    .update(FontMessage::Registered { hash, ok: true });
            }
        }
        flaxative_ui::testing::pass_wanted_names(app, local);
    }
    (fetched, most)
}
