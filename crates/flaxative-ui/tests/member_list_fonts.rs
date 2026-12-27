//! Member names in their name fonts (member cosmetics plan Task 29; spec §5.9, §5.10, Q6):
//! the font registry ([`LoadedFonts`]: lazy loads, no cap on how many, deduplication by content,
//! family collisions), the member list asking for the fonts of the rows near its viewport only,
//! the name drawn in the font once it is loaded and in `FONT_SANS_MEDIUM` otherwise, and a
//! server font never reaching anything but the member-list name.

use std::sync::Arc;

use flaxative_core::selectors::cosmetics::{RowCosmetics, RowFont};
use flaxative_core::{App, Avatar, CoreEvent};
use flaxative_ui::Local;
use flaxative_ui::cosmetic_fonts::{
    FALLBACK_FAMILIES, FONT_LOADS_IN_FLIGHT, LoadedFonts, MAX_NAME_CHECKS, Message as FontMessage,
    Refusal, Registration,
};
use flaxative_ui::images::FontBytes;
use flaxative_ui::screens::main::member_list::{self, ListKind, MemberViewport};
use flaxative_ui::screens::main::{self, MemberModel, media};
use flaxative_ui::theme::fonts::FONT_SANS_MEDIUM;
use fluxer_proto::models::FontFormat;
use fluxer_proto::{Snowflake, UserStatus};
use iced::Font;
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
#[path = "../../flaxative-platform/tests/common/sfnt.rs"]
#[allow(dead_code, reason = "one name-table helper of the font rules' tests")]
mod sfnt;
use common::name_fonts::{MEDIA, cosmetics_app, metrics, name_font_json};
use common::{GENERAL, GUILD, dispatch};

const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
/// The first of the made-up members of [`many_members`].
const FIRST: u64 = 1_554_250_000_000_000_000;

/// A row's font: `family` at `{media}/cosmetic-fonts/{id}/{hash}.ttf` of `media`.
fn row_font(media: &str, id: u64, family: &str) -> RowFont {
    RowFont {
        family: family.to_owned(),
        url: Url::parse(&format!("{media}/cosmetic-fonts/{id}/0a0b0c{id:02x}.ttf")).expect("url"),
        hash: format!("0a0b0c{id:02x}"),
        format: FontFormat::Ttf,
    }
}

/// Font bytes of `len` bytes told apart by `hash`, whose face registers under `family`.
fn bytes(hash: u8, len: usize, family: &str) -> FontBytes {
    FontBytes {
        bytes: Arc::from(vec![0u8; len]),
        hash: [hash; 32],
        metrics: metrics(family),
    }
}

/// `row`'s font arrives as `bytes` and, when it is handed to iced, iced registers it.
fn load(fonts: &mut LoadedFonts, row: &RowFont, bytes: FontBytes) -> bool {
    let metrics = bytes.metrics.clone();
    let hash = bytes.hash;
    let task = fonts.loaded(row, bytes, metrics);
    if task.is_some() {
        fonts.update(FontMessage::Registered { hash, ok: true });
    }
    task.is_some()
}

/// Charles, 2026-11-27: no client cap on name fonts. Two accounts on two instances with 30
/// fonts each (more than the server's 24 today, and 60 in all, past the old run cap of 48):
/// every one is fetched and used.
#[test]
fn every_font_of_two_instances_loads() {
    let mut fonts = LoadedFonts::default();
    let other = "http://127.0.0.3:4570/media";
    for (instance, media) in [MEDIA, other].into_iter().enumerate() {
        for i in 0..30u64 {
            let n = instance as u64 * 30 + i;
            let row = row_font(media, n, &format!("Font {n}"));
            assert!(fonts.want(&row), "font {n} is wanted");
            assert!(
                load(&mut fonts, &row, bytes(n as u8, 1024, &row.family)),
                "font {n} is handed to iced"
            );
            assert_eq!(
                fonts.font_for(&row),
                Some(Font::with_name(intern_name(&row)))
            );
        }
    }
    assert_eq!(fonts.by_hash.len(), 60);
    assert!(
        fonts
            .by_hash
            .values()
            .all(|font| font.state == Registration::Ready)
    );
    // A row wearing a font already loaded gets it, from any URL.
    let first_again = row_font("http://127.0.0.4:4568/media", 0, "Font 0");
    assert!(!load(&mut fonts, &first_again, bytes(0, 1024, "Font 0")));
    assert!(fonts.font_for(&first_again).is_some());
    assert_eq!(fonts.by_hash.len(), 60, "the same bytes once");
}

/// The family of the loaded font of `row` (the registry hands out `'static` names).
fn intern_name(row: &RowFont) -> &'static str {
    Box::leak(row.family.clone().into_boxed_str())
}

/// Nor a cap on their bytes: each file is at most 1 MiB (the loader's cap), and 30 of them
/// (past the old run cap of 24 MiB) all load; the registry counts what they hold.
#[test]
fn large_fonts_are_not_capped_in_total() {
    let mut fonts = LoadedFonts::default();
    let mib = 1024 * 1024;
    for i in 0..30u64 {
        let row = row_font(MEDIA, i, &format!("Big {i}"));
        assert!(fonts.want(&row), "font {i} is wanted");
        assert!(
            load(&mut fonts, &row, bytes(i as u8, mib, &row.family)),
            "font {i}"
        );
    }
    assert_eq!(fonts.by_hash.len(), 30);
    assert_eq!(fonts.bytes_total, 30 * mib);
}

#[test]
fn same_bytes_from_two_instances_load_once() {
    let mut fonts = LoadedFonts::default();
    let first = row_font("http://127.0.0.2:4568/media", 7, "Cosmetics Sans");
    let second = row_font("http://127.0.0.3:4570/media", 9, "Cosmetics Sans");
    assert!(load(&mut fonts, &first, bytes(42, 2048, "Cosmetics Sans")));
    // The same file from the second instance: known by its content, not loaded again.
    assert!(fonts.want(&second), "its URL is new: it is fetched once");
    let again = bytes(42, 2048, "Cosmetics Sans");
    let metrics = again.metrics.clone();
    assert!(
        fonts.loaded(&second, again, metrics).is_none(),
        "no second load"
    );
    assert_eq!(fonts.by_hash.len(), 1);
    assert_eq!(fonts.bytes_total, 2048);
    assert_eq!(fonts.font_for(&first), fonts.font_for(&second));
    assert!(fonts.font_for(&second).is_some());
    assert!(!fonts.want(&second), "and not fetched again");
}

#[test]
fn bundled_family_is_refused() {
    let mut fonts = LoadedFonts::default();
    // A payload naming a bundled family is not even fetched.
    for family in ["Fluxer Sans", "fluxer  mono", "FLUXER SANS"] {
        let row = row_font(MEDIA, 1, family);
        assert!(!fonts.want(&row), "{family:?} is not fetched");
        let arrived = bytes(1, 1024, family);
        let metrics = arrived.metrics.clone();
        assert!(fonts.loaded(&row, arrived, metrics).is_none());
        assert_eq!(fonts.font_for(&row), None);
        assert_eq!(fonts.refusal(&row), Some(Refusal::BundledFamily));
    }
    // Nor is a face that registers under one, whatever the payload says.
    let row = row_font(MEDIA, 2, "Cosmetics Sans");
    assert!(!load(&mut fonts, &row, bytes(2, 1024, "Fluxer Mono")));
    assert_eq!(fonts.refusal(&row), Some(Refusal::BundledFamily));
    assert!(fonts.by_hash.is_empty());
}

/// Review Focus 3: a loaded face joins the font system cosmic-text falls back to for the
/// glyphs a text's font lacks. Faces of the families its fallback lists name (on any platform)
/// would draw those glyphs in messages and popouts, so they are refused.
#[test]
fn fallback_family_is_refused() {
    let mut fonts = LoadedFonts::default();
    for (id, family) in [
        "Noto Sans Arabic",
        "noto  SANS",
        "DejaVu Sans",
        "Noto Color Emoji",
        "Segoe UI",
        "Apple Color Emoji",
    ]
    .into_iter()
    .enumerate()
    {
        let row = row_font(MEDIA, id as u64, family);
        assert!(!fonts.want(&row), "{family:?} is not fetched");
        assert!(!load(&mut fonts, &row, bytes(id as u8, 1024, family)));
        assert_eq!(
            fonts.refusal(&row),
            Some(Refusal::FallbackFamily),
            "{family:?}"
        );
        assert_eq!(fonts.font_for(&row), None);
    }
    assert!(fonts.by_hash.is_empty());
}

/// A family installed on this machine is refused: `Font::with_name` would pick the system's
/// face, and the server's would be one more fallback for it.
#[test]
fn installed_family_is_refused() {
    let installed = iced::advanced::graphics::text::font_system()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .raw()
        .db()
        .faces()
        .filter(|face| {
            !matches!(
                face.source,
                iced::advanced::graphics::text::cosmic_text::fontdb::Source::Binary(_)
            )
        })
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        // One the fallback lists do not name (those are refused as `FallbackFamily`).
        .find(|name| {
            !FALLBACK_FAMILIES
                .iter()
                .any(|fallback| fallback.eq_ignore_ascii_case(name))
        });
    let Some(family) = installed else {
        eprintln!("no system fonts outside the fallback lists: nothing to check");
        return;
    };
    let mut fonts = LoadedFonts::default();
    let row = row_font(MEDIA, 1, &family);
    assert!(!fonts.want(&row), "{family:?} is not fetched");
    assert!(!load(&mut fonts, &row, bytes(1, 1024, &family)));
    assert_eq!(
        fonts.refusal(&row),
        Some(Refusal::SystemFamily),
        "{family:?}"
    );
}

/// A face may register under more than one family (localised names): cosmic-text matches any
/// of them, so the registry checks every family of the face, not only the first.
#[test]
fn a_fallback_family_among_the_face_names_is_refused() {
    let mut fonts = LoadedFonts::default();
    let row = row_font(MEDIA, 1, "Cosmetics Sans");
    let mut arrived = bytes(1, 0, "Cosmetics Sans");
    arrived.bytes = Arc::from(sfnt::with_table_replaced(
        common::name_fonts::SANS,
        "name",
        sfnt::build_name_table(
            vec![
                sfnt::win_name(1, "Cosmetics Sans"),
                sfnt::NameRecord {
                    language: 0x401,
                    ..sfnt::win_name(1, "Noto Sans Arabic")
                },
            ],
            true,
        ),
    ));
    assert!(!load(&mut fonts, &row, arrived));
    assert_eq!(fonts.refusal(&row), Some(Refusal::FallbackFamily));
}

#[test]
fn same_family_other_hash_is_refused() {
    let mut fonts = LoadedFonts::default();
    let first = row_font("http://127.0.0.2:4568/media", 1, "Cosmetics Sans");
    assert!(load(&mut fonts, &first, bytes(1, 1024, "Cosmetics Sans")));
    // Another instance's font of the same family, other bytes.
    let other = row_font("http://127.0.0.3:4570/media", 1, "Cosmetics Sans");
    assert!(!load(&mut fonts, &other, bytes(2, 1024, "Cosmetics Sans")));
    assert_eq!(fonts.refusal(&other), Some(Refusal::FamilyTaken));
    assert_eq!(fonts.font_for(&other), None);
    assert!(fonts.font_for(&first).is_some(), "the first keeps its font");
    assert_eq!(fonts.by_hash.len(), 1);
}

#[test]
fn face_family_must_match_the_payload() {
    let mut fonts = LoadedFonts::default();
    let row = row_font(MEDIA, 1, "Cosmetics Sans");
    // The loader checked the rules but knows no payload: the registry matches the family.
    assert!(!load(&mut fonts, &row, bytes(1, 1024, "Cosmetics Serif")));
    assert_eq!(fonts.refusal(&row), Some(Refusal::FamilyMismatch));
    assert_eq!(fonts.font_for(&row), None);
}

/// A member row of `name` wearing `font`.
fn member(user: u64, name: &str, font: Option<RowFont>) -> MemberModel {
    MemberModel {
        user_id: Snowflake(user),
        name: name.to_owned(),
        status: UserStatus::Online,
        owner: false,
        role_color: None,
        bot: false,
        avatar: Avatar::Default(0),
        custom_status: None,
        game: None,
        cosmetics: font.map(|font| RowCosmetics {
            banner: None,
            font: Some(font),
            flag: None,
        }),
    }
}

#[test]
fn not_loaded_or_refused_draws_font_sans_medium() {
    let mut fonts = LoadedFonts::default();
    let sans = row_font(MEDIA, 1, "Cosmetics Sans");
    let plain = member(1, "plain", None);
    let wearing = member(2, "wearing", Some(sans.clone()));
    assert_eq!(member_list::name_font(&plain, &fonts), FONT_SANS_MEDIUM);
    // Not fetched yet.
    assert_eq!(member_list::name_font(&wearing, &fonts), FONT_SANS_MEDIUM);
    // Handed to iced, not registered yet.
    let arrived = bytes(1, 1024, "Cosmetics Sans");
    let metrics = arrived.metrics.clone();
    assert!(fonts.loaded(&sans, arrived, metrics).is_some());
    assert_eq!(member_list::name_font(&wearing, &fonts), FONT_SANS_MEDIUM);
    // Registered: the name is drawn in it once it passed its check.
    fonts.update(FontMessage::Registered {
        hash: [1; 32],
        ok: true,
    });
    assert_eq!(member_list::name_font(&wearing, &fonts), FONT_SANS_MEDIUM);
    assert!(flaxative_ui::testing::check_name(
        &mut fonts, &sans, "wearing", true
    ));
    assert_eq!(
        member_list::name_font(&wearing, &fonts),
        Font::with_name("Cosmetics Sans")
    );
    assert_eq!(member_list::name_font(&plain, &fonts), FONT_SANS_MEDIUM);
    // iced could not load it.
    let broken = row_font(MEDIA, 2, "Broken Face");
    let arrived = bytes(2, 1024, "Broken Face");
    let metrics = arrived.metrics.clone();
    assert!(fonts.loaded(&broken, arrived, metrics).is_some());
    fonts.update(FontMessage::Registered {
        hash: [2; 32],
        ok: false,
    });
    assert_eq!(
        member_list::name_font(&member(3, "broken", Some(broken)), &fonts),
        FONT_SANS_MEDIUM
    );
    // Refused.
    let refused = row_font(MEDIA, 3, "Fluxer Sans");
    assert!(!load(&mut fonts, &refused, bytes(3, 1024, "Fluxer Sans")));
    assert_eq!(
        member_list::name_font(&member(4, "refused", Some(refused)), &fonts),
        FONT_SANS_MEDIUM
    );
}

/// iced's answer for the name check of `name` in the font `hash`.
fn checked(hash: u8, name: &str, ok: bool, retry: bool) -> FontMessage {
    checked_at(hash, name, 1.0, ok, retry)
}

/// The same, for a check asked at the window scale `scale`.
fn checked_at(hash: u8, name: &str, scale: f32, ok: bool, retry: bool) -> FontMessage {
    FontMessage::NameChecked {
        hash: [hash; 32],
        name: name.to_owned(),
        scale_bits: scale.to_bits(),
        ok,
        retry,
    }
}

/// Cosmetics re-check, finding 5, and second re-check, should-fix 6: a name is checked at the
/// size the window draws it (16 px times the zoom times the monitor's factor). It is drawn in
/// its font only once it passed at the zoom times every monitor factor reported this run, the
/// current one included (iced redraws at a new factor before the `Rescaled` message reaches
/// the application, so a factor seen before must already be covered), and in the default font
/// before any factor is known. An answer for a size not asked changes nothing.
#[test]
fn a_name_is_checked_again_when_the_window_scale_changes() {
    let mut fonts = LoadedFonts::default();
    let sans = row_font(MEDIA, 1, "Cosmetics Sans");
    let in_sans = Some(Font::with_name("Cosmetics Sans"));
    assert!(load(&mut fonts, &sans, bytes(1, 1024, "Cosmetics Sans")));
    // The window opened; its factor is not known yet: the default font, nothing checked.
    assert!(!fonts.wants_name(&sans, "Alice"));
    assert!(fonts.name_to_check(&sans, "Alice").is_none());
    assert_eq!(fonts.font_for_name(&sans, "Alice"), None);

    // The monitor says 1.
    fonts.set_window_scale(1.0, Some(1.0));
    let (_, _, scale) = fonts.name_to_check(&sans, "Alice").expect("to check");
    assert_eq!(scale, 1.0);
    fonts.update(checked(1, "Alice", true, false));
    assert_eq!(fonts.font_for_name(&sans, "Alice"), in_sans);

    // 125 % zoom on a 1.5 monitor: checked at 1.25 x 1.5 and at 1.25 x 1 (the factor seen
    // before), the current one first.
    fonts.set_window_scale(1.25, Some(1.5));
    let current = 1.5_f32 * 1.25;
    assert_eq!(fonts.name_scale(), current);
    assert_eq!(
        fonts.font_for_name(&sans, "Alice"),
        None,
        "not checked at this size"
    );
    let (_, _, first) = fonts.name_to_check(&sans, "Alice").expect("to check");
    assert_eq!(first, current);
    let (_, _, second) = fonts
        .name_to_check(&sans, "Alice")
        .expect("the other factor");
    assert_eq!(second, 1.0_f32 * 1.25);
    assert!(
        fonts.name_to_check(&sans, "Alice").is_none(),
        "both pending"
    );
    // A late answer for the old size is not this size's.
    fonts.update(checked(1, "Alice", true, false));
    assert_eq!(fonts.font_for_name(&sans, "Alice"), None);
    fonts.update(checked_at(1, "Alice", current, true, false));
    assert_eq!(
        fonts.font_for_name(&sans, "Alice"),
        None,
        "not yet at the other factor's size"
    );
    fonts.update(checked_at(1, "Alice", second, true, false));
    assert_eq!(fonts.font_for_name(&sans, "Alice"), in_sans);
    // Back on the first monitor: both factors passed, drawn in the font at once.
    fonts.set_window_scale(1.25, Some(1.0));
    assert_eq!(fonts.font_for_name(&sans, "Alice"), in_sans);

    // A name that fails at one size is never drawn in the font this run.
    assert!(fonts.name_to_check(&sans, "Bob").is_some());
    fonts.update(checked_at(1, "Bob", 1.25, false, false));
    assert_eq!(fonts.font_for_name(&sans, "Bob"), None);

    // A scale that is no size is ignored.
    fonts.set_window_scale(f32::NAN, Some(0.0));
    fonts.set_window_scale(1.25, Some(f32::INFINITY));
    assert_eq!(fonts.name_scale(), 1.25);
    assert_eq!(fonts.font_for_name(&sans, "Alice"), in_sans);
}

/// Hostile-server review, finding 2: a name is drawn in a member's font only once the loader
/// checked that name in it (`ImageLoader::check_font_text`); a name that fails is drawn in the
/// default font, that name only.
#[test]
fn a_name_is_drawn_in_the_font_only_once_it_passed() {
    let mut fonts = LoadedFonts::default();
    fonts.set_window_scale(1.0, Some(1.0));
    let sans = row_font(MEDIA, 1, "Cosmetics Sans");
    let in_sans = Some(Font::with_name("Cosmetics Sans"));
    assert!(fonts.name_to_check(&sans, "Alice").is_none(), "no font yet");
    assert!(load(&mut fonts, &sans, bytes(1, 1024, "Cosmetics Sans")));
    assert!(fonts.font_for(&sans).is_some(), "registered");
    assert_eq!(fonts.font_for_name(&sans, "Alice"), None, "not checked yet");

    let (font, name, scale) = fonts.name_to_check(&sans, "Alice").expect("to check");
    assert_eq!((font.hash, name.as_str(), scale), ([1; 32], "Alice", 1.0));
    assert_eq!(font.bytes.len(), 1024, "the bytes kept for the check");
    assert!(fonts.name_to_check(&sans, "Alice").is_none(), "asked once");
    assert_eq!(fonts.font_for_name(&sans, "Alice"), None, "pending");
    fonts.update(checked(1, "Alice", true, false));
    assert_eq!(fonts.font_for_name(&sans, "Alice"), in_sans);

    // Bob's name fails: the default for Bob, for the run; Alice keeps the font.
    assert!(fonts.name_to_check(&sans, "Bob").is_some());
    fonts.update(checked(1, "Bob", false, false));
    assert_eq!(fonts.font_for_name(&sans, "Bob"), None);
    assert!(
        fonts.name_to_check(&sans, "Bob").is_none(),
        "not again this run"
    );
    assert_eq!(fonts.font_for_name(&sans, "Alice"), in_sans);
    assert_eq!(
        member_list::name_font(&member(1, "Alice", Some(sans.clone())), &fonts),
        Font::with_name("Cosmetics Sans")
    );
    assert_eq!(
        member_list::name_font(&member(2, "Bob", Some(sans.clone())), &fonts),
        FONT_SANS_MEDIUM
    );

    // A check that could not run (the gate was busy) is tried again, a few times.
    assert!(fonts.name_to_check(&sans, "Carol").is_some());
    for _ in 0..2 {
        fonts.update(checked(1, "Carol", false, true));
        assert!(fonts.name_to_check(&sans, "Carol").is_some(), "tried again");
    }
    fonts.update(checked(1, "Carol", false, true));
    assert!(fonts.name_to_check(&sans, "Carol").is_none(), "given up");
    assert_eq!(fonts.font_for_name(&sans, "Carol"), None);

    // An answer nobody asked for changes nothing.
    fonts.update(checked(1, "Dave", true, false));
    assert_eq!(fonts.font_for_name(&sans, "Dave"), None);
    fonts.update(checked(9, "Alice", true, false));
    let other = row_font(MEDIA, 2, "Other Face");
    assert_eq!(fonts.font_for_name(&other, "Alice"), None);
}

#[test]
fn the_names_checked_per_run_are_capped() {
    let mut fonts = LoadedFonts::default();
    fonts.set_window_scale(1.0, Some(1.0));
    let sans = row_font(MEDIA, 1, "Cosmetics Sans");
    assert!(load(&mut fonts, &sans, bytes(1, 1024, "Cosmetics Sans")));
    for n in 0..MAX_NAME_CHECKS {
        assert!(
            fonts.name_to_check(&sans, &format!("name {n}")).is_some(),
            "{n}"
        );
    }
    assert!(fonts.name_to_check(&sans, "one too many").is_none());
    assert_eq!(
        fonts.font_for_name(&sans, "one too many"),
        None,
        "the default font"
    );
}

/// The screen asks for the check of each name near the member list's viewport whose font is
/// registered, once per font and name.
#[test]
fn the_names_near_the_viewport_are_checked() {
    // Twenty members, all in font 5.
    let app = many_members(20, |_| 5);
    let mut local = Local::default();
    local.fonts.set_window_scale(1.0, Some(1.0));
    let model = main::model_with(&app, &local.member_list);
    assert!(
        media::wanted_names(&model, &local).is_empty(),
        "the font is not loaded"
    );
    let row = font_of(
        model
            .members
            .iter()
            .flat_map(|members| members.members())
            .next()
            .expect("a row"),
    )
    .expect("a font")
    .clone();
    assert!(load(&mut local.fonts, &row, bytes(5, 1024, &row.family)));
    let wanted = media::wanted_names(&model, &local);
    assert_eq!(wanted.len(), 20, "{wanted:?}");
    assert!(wanted.iter().all(|(font, _)| font.url == row.url));
    for (font, name) in &wanted {
        assert!(local.fonts.name_to_check(font, name).is_some());
    }
    assert!(
        media::wanted_names(&model, &local).is_empty(),
        "asked already"
    );
}

// --- The member list of a server with member cosmetics ---------------------------------

/// `count` online members from [`FIRST`], the `i`th wearing font `fonts(i)`.
fn many_members(count: u64, font: impl Fn(u64) -> u64) -> App {
    many_members_with(count, font, |_| "Many Fonts".to_owned())
}

/// As [`many_members`], the `i`th member's font of the family `family(i)`.
fn many_members_with(count: u64, font: impl Fn(u64) -> u64, family: impl Fn(u64) -> String) -> App {
    let mut app = cosmetics_app(Vec::new());
    let items: Vec<Value> = std::iter::once(json!({"group": {"id": "online", "count": count}}))
        .chain((0..count).map(|i| {
            let id = (FIRST + i).to_string();
            json!({"member": {
                "user": {"id": id, "username": format!("member{i:04}"),
                    "discriminator": "0000", "global_name": format!("Member {i:04}"),
                    "avatar": null, "bot": false, "system": false, "flags": 0},
                "nick": null, "avatar": null, "roles": [],
                "joined_at": "2026-10-02T18:04:11.000Z", "mute": false, "deaf": false,
                "cosmetics": name_font_json(1_560_000_000_000_000_000 + font(i), &family(i)),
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
            "member_count": count,
            "online_count": count,
            "groups": [{"id": "online", "count": count}],
            "ops": [{"op": "SYNC", "range": [0, count], "items": items}],
        },
    });
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    app
}

/// The rows (indexes into the list's members, one group after the other, as
/// [`member_list::visible_rows`] counts them) whose fonts the screen asks for.
fn rows_asked(app: &App, local: &Local) -> Vec<usize> {
    let model = main::model_with(app, &local.member_list);
    let wanted = media::wanted_fonts(&model, local);
    let whole = common::whole_list(app);
    let rows: Vec<&MemberModel> = whole.iter().flat_map(|group| &group.members).collect();
    wanted
        .iter()
        .map(|font| {
            rows.iter()
                .position(|row| font_of(row).is_some_and(|f| f.url == font.url))
                .expect("a row wears it")
        })
        .collect()
}

fn font_of(row: &MemberModel) -> Option<&RowFont> {
    row.cosmetics.as_ref().and_then(|c| c.font.as_ref())
}

#[test]
fn loads_lazily_only_for_visible_rows() {
    // 1,000 members, every one in a font of their own.
    let app = many_members(1_000, |i| i);
    let mut local = Local::default();
    let groups = &common::whole_list(&app);
    let rows: Vec<&MemberModel> = groups.iter().flat_map(|group| &group.members).collect();
    let viewport = MemberViewport {
        offset_y: 0.0,
        height: 400.0,
    };
    local.member_list.scrolled(viewport);
    let near = member_list::visible_rows(groups, ListKind::Community, viewport, false);

    // At the top: the fonts of the rows near the viewport, every one of them.
    let asked = rows_asked(&app, &local);
    let first_wearing: Vec<usize> = (0..rows.len())
        .filter(|i| near.contains(i) && font_of(rows[*i]).is_some())
        .collect();
    assert!(!first_wearing.is_empty());
    assert_eq!(asked, first_wearing, "the rows near the top");
    assert!(
        asked.iter().all(|i| near.contains(i)),
        "{asked:?} within {near:?}"
    );

    // Scrolled to the middle: the rows there, none of the top's.
    let middle = MemberViewport {
        offset_y: 21_000.0,
        height: 400.0,
    };
    local.member_list.scrolled(middle);
    let near = member_list::visible_rows(groups, ListKind::Community, middle, false);
    let asked = rows_asked(&app, &local);
    assert!(!asked.is_empty(), "{asked:?}");
    assert_eq!(
        asked.first(),
        Some(&near.start),
        "from the first row near the viewport"
    );
    assert!(
        asked.iter().all(|i| near.contains(i)),
        "{asked:?} within {near:?}"
    );
    assert!(asked.iter().all(|i| *i >= 400), "{asked:?}");

    // What is loaded or refused is not asked for again.
    for (n, i) in asked.iter().enumerate() {
        let font = font_of(rows[*i]).expect("the row's font").clone();
        local.fonts.asked(&font);
        let arrived = bytes(n as u8, 1024, "Many Fonts");
        let task = local.fonts.arrived(&font.url, arrived);
        // One family, many files: the first loads, the others are refused (its family is
        // taken by other bytes).
        assert_eq!(task.is_some(), n == 0, "font {n}");
    }
    let asked_now = rows_asked(&app, &local);
    assert!(
        asked_now.iter().all(|i| !asked.contains(i)),
        "{asked_now:?} asked again"
    );

    // Everyone in the same font: one file.
    let app = many_members(1_000, |_| 5);
    assert_eq!(rows_asked(&app, &Local::default()).len(), 1);

    // A server without member cosmetics asks for no font (the rows carry none: Task 22's
    // `row_cosmetics`).
    let mut plain = common::app_with_history(Vec::new());
    plain.apply(CoreEvent::Gateway(dispatch(MEMBER_LIST)));
    let model = main::model_with(&plain, &local.member_list);
    assert!(media::wanted_fonts(&model, &Local::default()).is_empty());
}

/// `count` online members from [`FIRST`], the `i`th wearing a font of its own, of the family
/// "Member Font {i}".
fn members_in_their_own_fonts(count: u64) -> App {
    many_members_with(count, |i| i, |i| format!("Member Font {i}"))
}

/// Charles, 2026-11-27: 100 members wearing 100 different fonts (past the old run cap of 48),
/// scrolled through: at every scroll position each row near the viewport ends up in its own
/// font, none left in the default font.
#[test]
fn every_visible_row_ends_up_in_its_font() {
    let app = members_in_their_own_fonts(100);
    let mut local = common::name_fonts::pending_local();
    let groups = &common::whole_list(&app);
    let rows: Vec<&MemberModel> = groups.iter().flat_map(|group| &group.members).collect();
    let wearing = rows.iter().filter(|row| font_of(row).is_some()).count();
    assert_eq!(wearing, 100, "the 100 members wear a font each");
    let mut seen = std::collections::BTreeSet::new();
    for offset in (0..=5_000).step_by(500) {
        let viewport = MemberViewport {
            offset_y: offset as f32,
            height: 400.0,
        };
        local.member_list.scrolled(viewport);
        let (_, most) = common::name_fonts::load_every_font(&app, &mut local);
        assert!(
            most <= FONT_LOADS_IN_FLIGHT,
            "{most} asked for in one frame"
        );
        for i in member_list::visible_rows(groups, ListKind::Community, viewport, false) {
            let row = rows[i];
            let Some(font) = font_of(row) else {
                continue;
            };
            assert_eq!(
                local.fonts.font_for_name(font, &row.name),
                Some(Font::with_name(intern_name(font))),
                "row {i} ({}) at {offset} is in its font ({:?})",
                row.name,
                local.fonts.refusal(font),
            );
            seen.insert(i);
        }
    }
    assert_eq!(seen.len(), 100, "every row wearing a font was in view once");
    assert_eq!(local.fonts.by_hash.len(), 100);
}

#[test]
fn bytes_nobody_asked_for_are_dropped() {
    let mut fonts = LoadedFonts::default();
    let row = row_font(MEDIA, 1, "Cosmetics Sans");
    assert!(
        fonts
            .arrived(&row.url, bytes(1, 1024, "Cosmetics Sans"))
            .is_none()
    );
    assert!(fonts.by_hash.is_empty());
    fonts.asked(&row);
    assert!(
        fonts
            .arrived(&row.url, bytes(1, 1024, "Cosmetics Sans"))
            .is_some()
    );
    assert!(
        fonts
            .arrived(&row.url, bytes(1, 1024, "Cosmetics Sans"))
            .is_none()
    );
}

mod view_tree {
    //! The headless tests, with what only they use.
    use super::common::name_fonts::{self, member_list_with};
    use super::common::{ADA, CHARLIE, user};
    use super::*;
    use flaxative_core::{ApiResult, UserAction};
    use iced::advanced::text::Paragraph as _;
    use iced::advanced::widget::{Tree, tree};

    const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");

    /// Ada's font ("Cosmetics Sans", the fixture font) loaded into `local`.
    fn load_ada_font(app: &App, local: &mut Local) {
        assert!(
            name_fonts::load_font(app, local, ADA, name_fonts::SANS, "Cosmetics Sans"),
            "ada's font is used"
        );
    }

    /// #general with a message of ada's mentioning her, ada wearing "Cosmetics Sans", her
    /// profile popout open from her member-list row, "@ad" in the composer (its mentions
    /// autocomplete open).
    fn everywhere_ada_shows() -> (App, Local) {
        use fluxer_proto::UserProfileResponse;
        // Charlie's later messages lift ada's above the autocomplete.
        let mut history = vec![super::common::message(
            1_554_260_000_000_000_001,
            ADA,
            "2026-11-11T14:00:00.000Z",
            &format!("hello <@{ADA}> and <@{CHARLIE}>"),
        )];
        for n in 2..6 {
            history.push(super::common::message(
                1_554_260_000_000_000_000 + n,
                CHARLIE,
                &format!("2026-11-11T14:0{n}:00.000Z"),
                &format!("message {n}"),
            ));
        }
        let mut app = cosmetics_app(history);
        member_list_with(
            &mut app,
            &[(
                ADA,
                name_font_json(name_fonts::COSMETICS_SANS, "Cosmetics Sans"),
            )],
            &[],
        );
        user(
            &mut app,
            UserAction::ComposerEdited {
                channel_id: GENERAL,
                text: "@ad".to_owned(),
                cursor: 3,
            },
        );
        let mut local = Local::default();
        local.account.messages.sync(&app);
        let actions = main::update(
            &mut local,
            main::Message::OpenProfile {
                user_id: Snowflake(ADA),
                guild_id: Some(GUILD),
                bounds: iced::Rectangle::new(
                    iced::Point::new(1024.0, 120.0),
                    iced::Size::new(248.0, 40.0),
                ),
            },
            &app,
        );
        for action in actions {
            app.apply(CoreEvent::User(action));
        }
        let profile: UserProfileResponse = serde_json::from_str(PROFILE).expect("profile fixture");
        app.apply(CoreEvent::Api(ApiResult::Profile {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            profile: Box::new(profile),
        }));
        (app, local)
    }

    type Paragraph = <iced::Renderer as iced::advanced::text::Renderer>::Paragraph;
    type TextState = iced::advanced::text::paragraph::Plain<Paragraph>;

    /// Every text widget of `tree` with its content and font, in tree order.
    fn texts(tree: &Tree, found: &mut Vec<(String, Font)>) {
        if tree.tag == tree::Tag::of::<TextState>() {
            let state = tree.state.downcast_ref::<TextState>();
            found.push((state.content().to_owned(), state.raw().font()));
        }
        for child in &tree.children {
            texts(child, found);
        }
    }

    fn frame_texts(app: &App, local: &Local) -> Vec<(String, Font)> {
        let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 720.0));
        let frame = harness.frame(flaxative_ui::view(app, local));
        let mut found = Vec::new();
        texts(frame.tree(), &mut found);
        found
    }

    fn bundled(font: Font) -> bool {
        matches!(
            font.family,
            iced::font::Family::Name("Fluxer Sans" | "Fluxer Mono")
        )
    }

    #[test]
    fn member_list_name_is_in_the_font_once_loaded() {
        let mut app = cosmetics_app(Vec::new());
        member_list_with(
            &mut app,
            &[(
                ADA,
                name_font_json(name_fonts::COSMETICS_SANS, "Cosmetics Sans"),
            )],
            &[],
        );
        let mut local = Local::default();
        // A name in the member list: after its first group's header.
        let font_of = |found: &[(String, Font)], name: &str| {
            found
                .iter()
                .skip_while(|(content, _)| !content.starts_with("Moderators"))
                .find(|(content, _)| content == name)
                .map(|(_, font)| *font)
                .unwrap_or_else(|| panic!("no {name:?} in {found:?}"))
        };
        // Not loaded: the default.
        let found = frame_texts(&app, &local);
        assert_eq!(font_of(&found, "ada"), FONT_SANS_MEDIUM);
        // Loaded: her font; the others' names keep the default.
        load_ada_font(&app, &mut local);
        let found = frame_texts(&app, &local);
        assert_eq!(font_of(&found, "ada"), Font::with_name("Cosmetics Sans"));
        assert_eq!(font_of(&found, "Charlie"), FONT_SANS_MEDIUM);
    }

    /// Hostile-server review, finding 2: a name whose check in the font failed is drawn in the
    /// default font; the font's other names keep it.
    #[test]
    fn a_name_that_failed_its_check_is_drawn_in_the_default() {
        let mut app = cosmetics_app(Vec::new());
        let sans = name_font_json(name_fonts::COSMETICS_SANS, "Cosmetics Sans");
        member_list_with(&mut app, &[(ADA, sans.clone()), (CHARLIE, sans)], &[]);
        let mut local = Local::default();
        let row = name_fonts::row_font_of(&app, ADA);
        assert!(flaxative_ui::testing::load_name_font(
            &mut local.fonts,
            &row,
            name_fonts::fixture_bytes(name_fonts::SANS, "Cosmetics Sans"),
        ));
        let in_the_list = |found: &[(String, Font)], name: &str| {
            found
                .iter()
                .skip_while(|(content, _)| !content.starts_with("Moderators"))
                .find(|(content, _)| content == name)
                .map(|(_, font)| *font)
                .unwrap_or_else(|| panic!("no {name:?} in {found:?}"))
        };
        // Registered, nothing checked yet: both in the default.
        let found = frame_texts(&app, &local);
        assert_eq!(in_the_list(&found, "ada"), FONT_SANS_MEDIUM);
        assert_eq!(in_the_list(&found, "Charlie"), FONT_SANS_MEDIUM);
        // Ada's name passes, Charlie's fails.
        assert!(flaxative_ui::testing::check_name(
            &mut local.fonts,
            &row,
            "ada",
            true
        ));
        assert!(!flaxative_ui::testing::check_name(
            &mut local.fonts,
            &row,
            "Charlie",
            false
        ));
        let found = frame_texts(&app, &local);
        assert_eq!(
            in_the_list(&found, "ada"),
            Font::with_name("Cosmetics Sans")
        );
        assert_eq!(in_the_list(&found, "Charlie"), FONT_SANS_MEDIUM);
    }

    /// A name with a glyph the font lacks ("Zoé"; the fixture font has no `é`) is still one
    /// text in her font: cosmic-text falls back to the bundled fonts for that glyph.
    #[test]
    fn a_name_the_font_cannot_fully_draw_keeps_the_font() {
        let mut app = cosmetics_app(Vec::new());
        member_list_with(
            &mut app,
            &[(
                ADA,
                name_font_json(name_fonts::COSMETICS_SANS, "Cosmetics Sans"),
            )],
            &[(ADA, "Zoé")],
        );
        let mut local = Local::default();
        load_ada_font(&app, &mut local);
        let found = frame_texts(&app, &local);
        assert!(
            found
                .iter()
                .skip_while(|(content, _)| !content.starts_with("Moderators"))
                .any(|(content, font)| content == "Zoé"
                    && *font == Font::with_name("Cosmetics Sans")),
            "{found:?}"
        );
    }

    /// Review Focus 3: with ada's font loaded, only her member-list name is drawn in it. Her
    /// message's author line, the mention pill, her profile popout and the autocomplete row
    /// use the bundled fonts: every text widget but that one has a bundled family, and drawn
    /// with and without her font loaded, the window differs only in the member list.
    #[test]
    fn server_font_never_reaches_messages_or_popouts() {
        let (app, without) = everywhere_ada_shows();
        let mut with = without.clone();
        load_ada_font(&app, &mut with);
        assert_eq!(without.fonts.by_hash.len(), 0);

        // The view tree: one text in a server font, her member-list name.
        let found = frame_texts(&app, &with);
        // (Texts with nothing to show keep the renderer's default font: they draw nothing.)
        let server: Vec<&(String, Font)> = found
            .iter()
            .filter(|(content, font)| !content.is_empty() && !bundled(*font))
            .collect();
        assert_eq!(
            server,
            vec![&("ada".to_owned(), Font::with_name("Cosmetics Sans"))],
            "{found:?}"
        );
        // Her name shows elsewhere too (the popout, the autocomplete), bundled.
        let elsewhere: Vec<&(String, Font)> = found
            .iter()
            .filter(|(content, _)| content.contains("Ada L.") || content == "ada")
            .collect();
        assert!(elsewhere.len() >= 3, "{found:?}");

        // The pixels: everything but the member list is drawn the same, including what
        // draws its text without a text widget (the message's mention pill, the overlays).
        let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia();
        let plain = offscreen.render(flaxative_ui::view(&app, &without), (1280, 720));
        let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia();
        let fonted = offscreen.render(flaxative_ui::view(&app, &with), (1280, 720));
        let list_left = 1280 - 264;
        let mut inside = 0;
        let mut outside = Vec::new();
        for (x, y, pixel) in plain.enumerate_pixels() {
            if fonted.get_pixel(x, y) != pixel {
                if x >= list_left {
                    inside += 1;
                } else {
                    outside.push((x, y));
                }
            }
        }
        if let Some(dir) = std::env::var_os("FLUXER_UI_DUMP_DIR") {
            let dir = std::path::Path::new(&dir);
            plain.save(dir.join("server_font_plain.png")).expect("dump");
            fonted
                .save(dir.join("server_font_fonted.png"))
                .expect("dump");
        }
        assert!(inside > 0, "ada's member-list name is drawn in her font");
        assert!(
            outside.is_empty(),
            "{} pixels outside the member list differ, first {:?}",
            outside.len(),
            outside.first()
        );
    }
}

/// Name fonts held back after two unclean ends in a row (cosmetics re-check, finding 3): the
/// first such refusal says so once, in plain words, as the menus' toast; later ones and other
/// refusals say nothing.
#[test]
fn fonts_held_back_after_crashes_are_said_once() {
    use flaxative_ui::images::ImageError;

    let mut local = Local::default();
    let other = ImageError::refused("font refused: FONT_TOO_MANY_GLYPHS");
    assert!(!media::font_refused(&mut local, &other));
    assert_eq!(local.account.menus.toast(0), None);

    let held_back = ImageError::refused("font refused: FONT_CRASHED_LAST_RUN");
    assert!(held_back.is_held_back_after_crashes());
    assert!(media::font_refused(&mut local, &held_back));
    assert_eq!(
        local.account.menus.toast(0),
        Some(media::FONTS_HELD_BACK_NOTICE)
    );
    assert!(!media::FONTS_HELD_BACK_NOTICE.contains("FONT_"));
    // Only once a run, whatever account is shown.
    assert!(!media::font_refused(&mut local, &held_back));
}
