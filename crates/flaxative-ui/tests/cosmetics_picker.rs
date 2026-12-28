//! The name banner and name font picker (member cosmetics plan Task 30; spec §5.8): the
//! guild menu's "Edit community profile" and its sheet, the live sample rows, the buttons and
//! what they send, the save's errors, the unavailable fonts, and Settings → Profile's "Name
//! style" card. None of it shows while the account's server has no member cosmetics.
//!
//! Every store here is on a local instance (`127.0.0.1:4567`, its media on `127.0.0.2:4568`),
//! and no effect of these tests is carried out.

use std::sync::Arc;
use std::time::Duration;

use flaxative_core::cosmetics::CosmeticsError;
use flaxative_core::menus::MenuItemKind;
use flaxative_core::menus::guild::{EDIT_COMMUNITY_PROFILE, guild as guild_menu};
use flaxative_core::selectors::cosmetics::{RowFont, picker_fonts};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreError, CoreEvent, Effect, SettingsTab, UserAction,
};
use flaxative_ui::Local;
use flaxative_ui::cosmetic_fonts::{FONT_LOADS_IN_FLIGHT, LoadedFonts};
use flaxative_ui::images::FontBytes;
use flaxative_ui::screens::main::cosmetics_picker::UNAVAILABLE;
use flaxative_ui::screens::main::cosmetics_picker::{
    self, BLOCKED_SAVE, Message as Pick, font_unavailable, preview_banner, preview_font,
    sample_themes,
};
use flaxative_ui::screens::main::modals::community_profile::{self, Message, State};
use flaxative_ui::screens::settings::profile;
use flaxative_ui::theme::Theme;
use fluxer_proto::Snowflake;
use fluxer_proto::models::{CosmeticsCatalogue, Nameplate, Patch, SetCosmetics};

mod common;
mod headless;
use common::GUILD;
use common::cosmetics::{DUNES, cosmetics_app, cosmetics_app_with};
use common::name_fonts::{COSMETICS_SANS, COSMETICS_SERIF, SANS, SERIF, metrics};

const CATALOGUE: &str = include_str!("../../../fixtures/cosmetics/catalogue.json");
const GUILD_NAMEPLATES: &str = include_str!("../../../fixtures/cosmetics/guild_nameplates.json");
/// "Aurora", the catalogue's animated banner.
const AURORA: Snowflake = Snowflake(1_560_000_000_000_000_101);
/// "Harbour lights", a banner of Forked's list as the server answers it.
const HARBOUR: Snowflake = Snowflake(1_560_000_000_000_000_301);

fn debug<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

fn cosmetics_requests(effects: &[Effect]) -> Vec<ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } if req.is_cosmetics() => Some(req.clone()),
            _ => None,
        })
        .collect()
}

/// The store with what the picker lists: the catalogue (Aurora, Dunes; Cosmetics Sans and
/// Serif) and Forked's banners (Harbour lights, Fireflies), as answered after the sheet's
/// row was clicked.
fn listed(cosmetics: bool) -> App {
    let mut app = cosmetics_app_with(cosmetics, &[]);
    app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(GUILD)));
    let catalogue: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    let nameplates: Vec<Nameplate> =
        serde_json::from_str(GUILD_NAMEPLATES).expect("guild nameplates");
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates,
    }));
    app
}

/// The sheet open for Forked.
fn open_sheet(app: &App) -> State {
    let mut state = State::default();
    community_profile::open_on(&mut state, &[UserAction::OpenCosmeticsPicker(GUILD)]);
    assert_eq!(community_profile::model(app, &state), Some(GUILD));
    state
}

#[test]
/// "Edit community profile" opens the cosmetics sheet only with member cosmetics; without
/// them it opens Settings → Profile with the community (Community profiles 7, #1092; spec
/// §5.9).
fn guild_menu_row_opens_the_sheet_only_when_supported() {
    let app = cosmetics_app(&[]);
    let row = guild_menu(&app, GUILD)
        .groups
        .into_iter()
        .flatten()
        .find(|item| item.label == EDIT_COMMUNITY_PROFILE)
        .expect("the row, with member cosmetics");
    assert_eq!(row.id.as_str(), "edit-community-profile");
    match &row.kind {
        MenuItemKind::Action(action) => assert_eq!(
            debug(action),
            debug(&UserAction::OpenCosmeticsPicker(GUILD))
        ),
        other => panic!("not an action row: {other:?}"),
    }
    // The row opens the sheet; the store fetches what it lists.
    let mut state = State::default();
    community_profile::open_on(&mut state, &[UserAction::OpenCosmeticsPicker(GUILD)]);
    assert_eq!(community_profile::model(&app, &state), Some(GUILD));

    // Without the capability: the row opens the community's profile page, not the sheet;
    // opening the sheet anyway shows nothing and sends nothing.
    let mut app = cosmetics_app_with(false, &[]);
    let row = guild_menu(&app, GUILD)
        .groups
        .into_iter()
        .flatten()
        .find(|item| item.label == EDIT_COMMUNITY_PROFILE)
        .expect("the row on every server");
    match &row.kind {
        MenuItemKind::Action(action) => assert_eq!(
            debug(action),
            debug(&UserAction::OpenCommunityProfile(GUILD))
        ),
        other => panic!("not an action row: {other:?}"),
    }
    assert_eq!(community_profile::model(&app, &state), None);
    let effects = app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(GUILD)));
    assert!(cosmetics_requests(&effects).is_empty());
}

/// The texts of the sheet of `state` over an empty screen.
fn sheet_texts(app: &App, state: &State, fonts: &LoadedFonts) -> Vec<String> {
    let media = flaxative_ui::screens::main::media::State::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2000.0));
    let mut frame = harness.frame(community_profile::over(
        iced::widget::space().into(),
        app,
        state,
        &media,
        fonts,
        true,
        |message| message,
    ));
    harness.texts(&mut frame)
}

#[test]
fn sheet_has_name_banner_and_name_font_sections() {
    let app = listed(true);
    let state = open_sheet(&app);
    // The sections the sheet draws are the store's: "None", "Instance", then Forked.
    let titles: Vec<String> = cosmetics_picker::sections(&app, Some(GUILD))
        .iter()
        .map(|section| debug(&section.title))
        .collect();
    assert_eq!(titles.len(), 3, "{titles:?}");
    {
        let texts = sheet_texts(&app, &state, &LoadedFonts::default());
        let at = |label: &str| {
            texts
                .iter()
                .position(|text| text == label)
                .unwrap_or_else(|| panic!("no {label:?} in {texts:?}"))
        };
        assert!(at(community_profile::TITLE) < at(cosmetics_picker::NAME_BANNER));
        assert!(at(cosmetics_picker::NAME_BANNER) < at("None"));
        assert!(at("None") < at(cosmetics_picker::INSTANCE));
        assert!(at(cosmetics_picker::INSTANCE) < at("Aurora"));
        assert!(at("Dunes") < at("Harbour lights"));
        assert!(at("Harbour lights") < at(cosmetics_picker::NAME_FONT));
        assert!(at(cosmetics_picker::NAME_FONT) < at("Default"));
        assert!(
            texts
                .iter()
                .any(|text| text == "Cosmetics Sans · OFL-1.1 · The Fluxer test font authors"),
            "{texts:?}"
        );
        for button in [
            cosmetics_picker::REMOVE,
            cosmetics_picker::USE_IN_ALL_COMMUNITIES,
            cosmetics_picker::SAVE,
        ] {
            at(button);
        }
    }
}

/// The messages a left click on the sheet's text `label` publishes.
fn click_on_sheet(app: &App, state: &State, label: &str) -> Vec<Message> {
    let media = flaxative_ui::screens::main::media::State::default();
    let fonts = LoadedFonts::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2000.0));
    let mut frame =
        harness.frame(community_profile::card(app, state, &media, &fonts).expect("the sheet"));
    let at = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| bounds.center())
        .unwrap_or_else(|| panic!("no {label:?} on the sheet"));
    harness.click(&mut frame, at, iced::mouse::Button::Left)
}

#[test]
/// Above the sections, under the community's name: the line saying what the community's
/// profile page edits and its "Edit in Profile settings" button (Community profiles 12,
/// #1092; spec §5.9).
fn the_sheet_has_the_row_and_its_button() {
    let app = listed(true);
    let state = open_sheet(&app);
    let texts = sheet_texts(&app, &state, &LoadedFonts::default());
    let at = |label: &str| {
        texts
            .iter()
            .position(|text| text == label)
            .unwrap_or_else(|| panic!("no {label:?} in {texts:?}"))
    };
    assert_eq!(
        community_profile::PROFILE_FIELDS_LINE,
        "Nickname, avatar, banner, bio, pronouns and accent color"
    );
    assert_eq!(
        community_profile::EDIT_IN_PROFILE_SETTINGS,
        "Edit in Profile settings"
    );
    assert!(at(community_profile::TITLE) < at("Forked"));
    assert!(at("Forked") < at(community_profile::PROFILE_FIELDS_LINE));
    assert!(
        at(community_profile::PROFILE_FIELDS_LINE)
            < at(community_profile::EDIT_IN_PROFILE_SETTINGS)
    );
    assert!(at(community_profile::EDIT_IN_PROFILE_SETTINGS) < at(cosmetics_picker::NAME_BANNER));
}

#[test]
/// "Edit in Profile settings" closes the sheet and tells the store
/// `OpenCommunityProfile(guild)`, which opens Settings → Profile with the community as the
/// scope (Community profiles 12, #1092; spec §5.9).
fn the_button_closes_the_sheet_and_opens_the_page() {
    let mut app = listed(true);
    let mut state = open_sheet(&app);
    // A draft in the picker goes with the sheet.
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(AURORA))),
        &app,
    );
    let messages = click_on_sheet(&app, &state, community_profile::EDIT_IN_PROFILE_SETTINGS);
    assert_eq!(messages, vec![Message::EditInSettings]);
    let actions: Vec<UserAction> = messages
        .into_iter()
        .flat_map(|message| community_profile::update(&mut state, message, &app))
        .collect();
    assert_eq!(state, State::default(), "the sheet is closed");
    assert_eq!(community_profile::model(&app, &state), None);
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::OpenCommunityProfile(GUILD)])
    );

    // Through the main screen: the sheet goes and the store opens the page on Forked.
    let mut local = Local::default();
    local.account.community_profile = open_sheet(&app);
    let told = flaxative_ui::screens::main::update(
        &mut local,
        flaxative_ui::screens::main::Message::CommunityProfile(Message::EditInSettings),
        &app,
    );
    assert_eq!(local.account.community_profile, State::default());
    assert_eq!(
        debug(&told),
        debug(&vec![UserAction::OpenCommunityProfile(GUILD)])
    );
    for action in told {
        app.apply(CoreEvent::User(action));
    }
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    assert_eq!(
        app.profile_edit.scope,
        flaxative_core::profile_edit::community::ProfileScope::Community(GUILD)
    );

    // A closed sheet sends nothing.
    let mut closed = State::default();
    assert!(community_profile::update(&mut closed, Message::EditInSettings, &app).is_empty());
}

#[test]
fn clicking_a_banner_previews_on_the_live_sample_row_in_both_themes() {
    let app = listed(true);
    let mut state = open_sheet(&app);
    assert_eq!(preview_banner(&app, &state.picker, Some(GUILD)), None);
    let actions = community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(Snowflake(DUNES.0)))),
        &app,
    );
    // Nothing is sent before a button.
    assert!(actions.is_empty());
    let dunes = preview_banner(&app, &state.picker, Some(GUILD)).expect("Dunes on the samples");
    assert_eq!(dunes.still_1x, common::cosmetics::still_1x(DUNES));
    // The samples are drawn in the window's theme and in the other one.
    assert_eq!(sample_themes(Theme::DARK), [Theme::DARK, Theme::LIGHT]);
    assert_eq!(sample_themes(Theme::LIGHT), [Theme::LIGHT, Theme::DARK]);
    assert_eq!(sample_themes(Theme::COAL), [Theme::COAL, Theme::LIGHT]);

    // A font picked shows on them too, and "None" takes the banner off.
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Font(Some(Snowflake(COSMETICS_SERIF)))),
        &app,
    );
    assert_eq!(
        preview_font(&app, &state.picker, Some(GUILD)).map(|font| font.family),
        Some("Cosmetics Serif".to_owned())
    );
    community_profile::update(&mut state, Message::Picker(Pick::Banner(None)), &app);
    assert_eq!(preview_banner(&app, &state.picker, Some(GUILD)), None);
}

fn sent(app: &mut App, actions: &[UserAction]) -> Vec<ApiRequest> {
    actions
        .iter()
        .flat_map(|action| cosmetics_requests(&app.apply(CoreEvent::User(action.clone()))))
        .collect()
}

#[test]
fn save_remove_and_use_in_all_communities_send_their_actions() {
    let mut app = listed(true);
    let mut state = open_sheet(&app);
    // "Save" with nothing picked sends nothing.
    assert!(community_profile::update(&mut state, Message::Picker(Pick::Save), &app).is_empty());

    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(HARBOUR))),
        &app,
    );
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Save), &app);
    let choice = SetCosmetics {
        nameplate_id: Patch::Set(HARBOUR),
        name_font_id: Patch::Keep,
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
    };
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::SaveCosmetics {
            guild: GUILD,
            choice
        }])
    );
    assert_eq!(
        debug(&sent(&mut app, &actions)),
        debug(&vec![ApiRequest::SetMemberCosmetics {
            guild_id: GUILD,
            choice,
        }])
    );

    // "Remove" takes the banner and the font off in the community.
    let mut state = open_sheet(&app);
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Remove), &app);
    let cleared = SetCosmetics {
        nameplate_id: Patch::Clear,
        name_font_id: Patch::Clear,
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
    };
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::SaveCosmetics {
            guild: GUILD,
            choice: cleared,
        }])
    );

    // "Use in all communities" sends what the sheet shows, both parts.
    let mut app = listed(true);
    let mut state = open_sheet(&app);
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Font(Some(Snowflake(COSMETICS_SANS)))),
        &app,
    );
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Everywhere), &app);
    let everywhere = SetCosmetics {
        nameplate_id: Patch::Clear,
        name_font_id: Patch::Set(Snowflake(COSMETICS_SANS)),
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
    };
    let effects: Vec<Effect> = actions
        .iter()
        .flat_map(|action| app.apply(CoreEvent::User(action.clone())))
        .collect();
    assert_eq!(
        debug(&cosmetics_requests(&effects)),
        debug(&vec![ApiRequest::SetCosmeticsEverywhere(everywhere)])
    );
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some(*id),
            _ => None,
        })
        .expect("the request");
    // The answer is said under the sections.
    app.apply(CoreEvent::Api(ApiResult::CosmeticsEverywhere {
        id,
        accepted: serde_json::from_value(serde_json::json!({"guild_count": 3, "skipped_count": 1}))
            .expect("accepted"),
    }));
    assert_eq!(
        cosmetics_picker::status(&app, &state.picker).as_deref(),
        Some("Applied in 3 communities. 1 community blocks this banner and was skipped.")
    );

    // Closing the sheet forgets its draft.
    community_profile::update(&mut state, Message::Close, &app);
    assert_eq!(state, State::default());
}

/// The sheet's "Save" clicked: what it tells the store.
#[test]
fn save_is_clicked_on_the_sheet() {
    let app = listed(true);
    let mut state = open_sheet(&app);
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(AURORA))),
        &app,
    );
    let media = flaxative_ui::screens::main::media::State::default();
    let fonts = LoadedFonts::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2000.0));
    let messages = {
        let mut frame = harness
            .frame(community_profile::card(&app, &state, &media, &fonts).expect("the sheet"));
        let at = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == cosmetics_picker::SAVE)
            .map(|(_, bounds)| bounds.center())
            .expect("Save");
        harness.click(&mut frame, at, iced::mouse::Button::Left)
    };
    assert_eq!(
        messages,
        vec![Message::Picker(Pick::Save)],
        "at the Save button"
    );
    let actions: Vec<UserAction> = messages
        .into_iter()
        .flat_map(|message| community_profile::update(&mut state, message, &app))
        .collect();
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::SaveCosmetics {
            guild: GUILD,
            choice: SetCosmetics {
                nameplate_id: Patch::Set(AURORA),
                name_font_id: Patch::Keep,
                personal_nameplate_id: Patch::Keep,
                flag: fluxer_proto::models::Patch::Keep,
            },
        }])
    );
}

#[test]
fn blocked_save_shows_the_error() {
    let mut app = listed(true);
    let mut state = open_sheet(&app);
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(HARBOUR))),
        &app,
    );
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Save), &app);
    let effects = app.apply(CoreEvent::User(actions[0].clone()));
    // Nothing is said while the save is on its way.
    assert_eq!(cosmetics_picker::status(&app, &state.picker), None);
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some(*id),
            _ => None,
        })
        .expect("the save");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 403,
            code: Some("NAMEPLATE_BLOCKED_IN_GUILD".to_owned()),
            message: "Blocked".to_owned(),
        },
    });
    assert_eq!(app.cosmetics.picker.error, Some(CosmeticsError::Blocked));
    assert_eq!(
        cosmetics_picker::status(&app, &state.picker).as_deref(),
        Some(BLOCKED_SAVE)
    );
    assert!(BLOCKED_SAVE.contains("community blocks"));
    assert!(
        sheet_texts(&app, &state, &LoadedFonts::default())
            .iter()
            .any(|text| text == BLOCKED_SAVE)
    );
    // A sheet opened afresh does not say it again.
    let state = open_sheet(&app);
    assert_eq!(cosmetics_picker::status(&app, &state.picker), None);
}

/// The catalogue font `id` as the picker lists it.
fn picker_font(app: &App, id: u64) -> RowFont {
    picker_fonts(app)
        .into_iter()
        .find(|option| option.id == Some(Snowflake(id)))
        .and_then(|option| option.font)
        .expect("the font")
}

fn bytes(file: &'static [u8], family: &str, tag: u8) -> FontBytes {
    let mut hash = [tag; 32];
    hash[31] = u8::try_from(file.len() % 251).unwrap_or(0);
    FontBytes {
        bytes: Arc::from(file),
        hash,
        metrics: metrics(family),
    }
}

#[test]
fn unavailable_font_listed_as_unavailable() {
    let app = listed(true);
    let mut fonts = LoadedFonts::default();
    let sans = picker_font(&app, COSMETICS_SANS);
    let serif = picker_font(&app, COSMETICS_SERIF);
    // Sans loads; the face of Serif's file registers under another family: refused.
    assert!(flaxative_ui::testing::load_name_font(
        &mut fonts,
        &sans,
        bytes(SANS, "Cosmetics Sans", 1)
    ));
    assert!(!flaxative_ui::testing::load_name_font(
        &mut fonts,
        &serif,
        bytes(SERIF, "Another Family", 2)
    ));
    let images = flaxative_ui::images::Images::default();
    assert!(!font_unavailable(&sans, &fonts, &images));
    assert!(font_unavailable(&serif, &fonts, &images));
    {
        let state = open_sheet(&app);
        let texts = sheet_texts(&app, &state, &fonts);
        assert!(
            texts
                .iter()
                .any(|text| *text == format!("Cosmetics Serif · {UNAVAILABLE}")),
            "{texts:?}"
        );
        assert!(
            !texts
                .iter()
                .any(|text| text.starts_with("Cosmetics Sans") && text.contains(UNAVAILABLE))
        );
    }
}

/// Settings → Profile open on `app`.
fn on_profile(app: &mut App) {
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
}

#[test]
fn profile_card_use_in_all_my_communities_calls_everywhere() {
    let mut app = listed(true);
    on_profile(&mut app);
    let mut state = profile::State::default();
    // Opening the tab fetches what the card lists, once.
    let actions = profile::sync(&mut state, &app);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, UserAction::OpenCosmeticsPicker(_))),
        "{actions:?}"
    );
    assert!(
        !profile::sync(&mut state, &app)
            .iter()
            .any(|action| matches!(action, UserAction::OpenCosmeticsPicker(_)))
    );
    let media = flaxative_ui::screens::main::media::State::default();
    assert!(profile::name_style(&app, &state, &media, None).is_some());

    // Nothing picked: nothing to send.
    assert!(matches!(
        profile::update(
            &mut state,
            profile::Message::NameStyle(Pick::Everywhere),
            &app
        ),
        profile::Outcome::None
    ));
    profile::update(
        &mut state,
        profile::Message::NameStyle(Pick::Banner(Some(Snowflake(DUNES.0)))),
        &app,
    );
    let outcome = profile::update(
        &mut state,
        profile::Message::NameStyle(Pick::Everywhere),
        &app,
    );
    let choice = SetCosmetics {
        nameplate_id: Patch::Set(Snowflake(DUNES.0)),
        name_font_id: Patch::Keep,
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
    };
    let profile::Outcome::Action(action) = outcome else {
        panic!("not an action: {outcome:?}");
    };
    assert_eq!(
        debug(&action),
        debug(&UserAction::CosmeticsEverywhere(choice))
    );
    assert_eq!(
        debug(&sent(&mut app, &[action])),
        debug(&vec![ApiRequest::SetCosmeticsEverywhere(choice)])
    );
    {
        let local = Local::default();
        let texts = profile_texts(&app, &state, &local);
        assert!(texts.iter().any(|text| text == profile::NAME_STYLE));
        assert!(
            texts
                .iter()
                .any(|text| text == profile::USE_IN_ALL_MY_COMMUNITIES)
        );
    }
}

#[test]
fn switching_the_shown_account_forgets_the_name_style_draft() {
    // Account A on My Profile picks Dunes; the window then shows account B (another server),
    // also on My Profile. B starts from an empty draft, asks for its own lists, and "Use in
    // all my communities" never sends A's banner id to B's server.
    let mut a = listed(true);
    on_profile(&mut a);
    let mut b = a.clone();
    b.session.instance = url::Url::parse("http://localhost:4568/").expect("instance URL");
    let mut state = profile::State::default();
    profile::sync(&mut state, &a);
    profile::update(
        &mut state,
        profile::Message::NameStyle(Pick::Banner(Some(Snowflake(DUNES.0)))),
        &a,
    );
    let outcome = profile::update(
        &mut state,
        profile::Message::NameStyle(Pick::Everywhere),
        &a,
    );
    assert!(
        matches!(outcome, profile::Outcome::Action(_)),
        "{outcome:?}"
    );

    let actions = profile::sync(&mut state, &b);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, UserAction::OpenCosmeticsPicker(_))),
        "B asks for its own lists: {actions:?}"
    );
    assert_eq!(
        state.name_style,
        flaxative_ui::screens::main::cosmetics_picker::State::default(),
        "A's draft and its sent mark are gone"
    );
    assert!(matches!(
        profile::update(
            &mut state,
            profile::Message::NameStyle(Pick::Everywhere),
            &b
        ),
        profile::Outcome::None
    ));
    // The same account again keeps its draft.
    profile::update(
        &mut state,
        profile::Message::NameStyle(Pick::Banner(Some(Snowflake(DUNES.0)))),
        &b,
    );
    assert!(
        !profile::sync(&mut state, &b)
            .iter()
            .any(|action| matches!(action, UserAction::OpenCosmeticsPicker(_)))
    );
    assert_ne!(
        state.name_style,
        flaxative_ui::screens::main::cosmetics_picker::State::default()
    );
}

fn profile_texts(app: &App, state: &profile::State, local: &Local) -> Vec<String> {
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 4000.0));
    let mut frame = harness.frame(profile::view(app, state, &local.media, Some(&local.fonts)));
    harness.texts(&mut frame)
}

#[test]
fn profile_card_hidden_when_unsupported() {
    let mut app = cosmetics_app_with(false, &[]);
    on_profile(&mut app);
    let mut state = profile::State::default();
    let actions = profile::sync(&mut state, &app);
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, UserAction::OpenCosmeticsPicker(_)))
    );
    let effects: Vec<Effect> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    assert!(cosmetics_requests(&effects).is_empty());
    let media = flaxative_ui::screens::main::media::State::default();
    assert!(profile::name_style(&app, &state, &media, None).is_none());
    {
        let texts = profile_texts(&app, &state, &Local::default());
        assert!(!texts.iter().any(|text| text == profile::NAME_STYLE));
    }
}

/// The picker's banners and fonts are asked for while it shows, through the restricted
/// loader's lists, the picker's before the member list's.
#[test]
fn the_open_picker_asks_for_its_banners_and_fonts() {
    let app = listed(true);
    let mut local = Local::default();
    let model = flaxative_ui::screens::main::model(&app);
    assert!(flaxative_ui::screens::main::media::picker_wanted_fonts(&app, &local).is_empty());
    local.account.community_profile = open_sheet(&app);
    let banners = flaxative_ui::screens::main::media::banners_wanted(&model, &app, &local);
    assert_eq!(banners.len(), 4, "{banners:?}");
    assert!(
        banners
            .iter()
            .all(|url| url.host_str() == Some("127.0.0.2"))
    );
    let fonts = flaxative_ui::screens::main::media::picker_wanted_fonts(&app, &local);
    assert_eq!(fonts.len(), 2);
    // Without the capability, nothing.
    let app = cosmetics_app_with(false, &[]);
    assert!(flaxative_ui::screens::main::media::picker_wanted_fonts(&app, &local).is_empty());
}

/// The store with a catalogue of `count` fonts, "Catalogue Font 0" to
/// "Catalogue Font {count - 1}", as the server answers it, and the sheet open for Forked.
fn font_catalogue(count: u64) -> App {
    let mut app = listed(true);
    let mut catalogue: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("catalogue");
    catalogue.fonts = (0..count)
        .map(|index| {
            serde_json::from_value(serde_json::json!({
                "id": (1_560_000_000_000_030_000 + index).to_string(),
                "display_name": format!("Catalogue Font {index}"),
                "family": format!("Catalogue Font {index}"),
                "asset": format!("{:08x}", 0x2000_0000 + index),
                "format": "ttf",
                "licence": "OFL-1.1",
                "licence_url": "https://openfontlicense.org/open-font-license-official-text/",
                "attribution": "The Fluxer test font authors",
            }))
            .expect("a font")
        })
        .collect();
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    app
}

/// Charles, 2026-11-27: the client loads every font the server offers. A catalogue of 60
/// fonts (past the server's 24 today and the old run cap of 48): while the picker shows, all
/// 60 are fetched and loaded, and every font row draws the user's name in its own font.
#[test]
fn every_font_of_a_long_catalogue_loads_and_each_row_is_in_its_own_font() {
    let app = font_catalogue(60);
    let options = picker_fonts(&app);
    assert_eq!(options.len(), 61, "Default and the 60 fonts");
    let mut local = common::name_fonts::pending_local();
    local.account.community_profile = open_sheet(&app);
    let (fetched, most) = common::name_fonts::load_every_font(&app, &mut local);
    assert_eq!(fetched.len(), 60, "each font once");
    assert!(
        most <= FONT_LOADS_IN_FLIGHT,
        "{most} asked for in one frame"
    );
    assert_eq!(local.fonts.by_hash.len(), 60);
    let me = app.session.user().expect("logged in").id;
    let name = flaxative_core::selectors::members::display_name(&app, me, Some(GUILD));
    let cx = cosmetics_picker::Context {
        app: &app,
        guild: Some(GUILD),
        state: &local.account.community_profile.picker,
        media: &local.media,
        fonts: Some(&local.fonts),
    };
    for option in options.iter().skip(1) {
        let font = option.font.as_ref().expect("a file");
        let family: &'static str = Box::leak(font.family.clone().into_boxed_str());
        assert_eq!(
            local.fonts.font_for_name(font, &name),
            Some(iced::Font::with_name(family)),
            "{} is drawn in its font",
            option.display_name
        );
        assert_eq!(
            cosmetics_picker::font_row_font(cx, option),
            iced::Font::with_name(family),
            "{}'s row draws the name in its font",
            option.display_name
        );
    }
    assert_eq!(
        cosmetics_picker::font_row_font(cx, &options[0]),
        flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
        "Default"
    );
}

/// A long font list scrolled: the fonts of the rows that came into view are asked for before
/// the others (the sample rows' first), a few at a time; while their loads are on their way
/// nothing more is asked for, and once they arrive the next ones are, until every font of the
/// list is loaded.
#[test]
fn a_long_font_list_loads_the_rows_in_view_first() {
    let app = font_catalogue(60);
    let options = picker_fonts(&app);
    let id = |index: usize| options[index + 1].id.expect("a font");
    let url = |index: usize| {
        options[index + 1]
            .font
            .as_ref()
            .expect("a file")
            .url
            .clone()
    };
    let mut local = common::name_fonts::pending_local();
    local.account.community_profile = open_sheet(&app);
    // Scrolled to the end: the last rows say they are in view, and font 3 is picked.
    for index in 55..60 {
        community_profile::update(
            &mut local.account.community_profile,
            Message::Picker(Pick::FontShown(id(index))),
            &app,
        );
    }
    community_profile::update(
        &mut local.account.community_profile,
        Message::Picker(Pick::Font(Some(id(3)))),
        &app,
    );
    let first = common::name_fonts::fonts_asked_now(&app, &local);
    assert_eq!(
        first
            .iter()
            .map(|font| font.url.clone())
            .collect::<Vec<_>>(),
        [url(3), url(55), url(56), url(57)],
        "the picked one, then the rows in view, {FONT_LOADS_IN_FLIGHT} at a time"
    );
    for font in &first {
        local.fonts.asked(font);
        let _ = local
            .media
            .images
            .request_restricted(&font.url, flaxative_ui::images::RestrictedKind::Font);
    }
    assert!(
        common::name_fonts::fonts_asked_now(&app, &local).is_empty(),
        "nothing more while {FONT_LOADS_IN_FLIGHT} are on their way"
    );
    // One fails: it waits for its retry, and the others go on meanwhile.
    local
        .media
        .images
        .update(flaxative_ui::images::Message::FontLoaded {
            load_id: local.media.images.loading_id(&url(55)).expect("load in flight"),
            url: url(55),
            result: Err(flaxative_ui::images::ImageError("503".to_owned())),
        });
    let next = common::name_fonts::fonts_asked_now(&app, &local);
    assert_eq!(
        next.iter().map(|font| font.url.clone()).collect::<Vec<_>>(),
        [url(58)],
        "the next row in view, not the failed one again"
    );
    // The rows hidden again: the rest comes in list order.
    for index in 55..60 {
        community_profile::update(
            &mut local.account.community_profile,
            Message::Picker(Pick::FontHidden(id(index))),
            &app,
        );
    }
    let next = common::name_fonts::fonts_asked_now(&app, &local);
    assert_eq!(
        next.iter().map(|font| font.url.clone()).collect::<Vec<_>>(),
        [url(0)],
        "then the list from its top"
    );
}

/// Hostile-server review, finding 2: the open picker has the user's own name, which its
/// samples and font rows draw, checked in each font it lists once that font is registered;
/// the name is drawn in a font only once it passed there.
#[test]
fn the_open_picker_checks_the_own_name_in_its_fonts() {
    use flaxative_ui::screens::main::media::picker_wanted_names;
    let app = listed(true);
    let mut local = Local::default();
    // The window has said its monitor's factor.
    local.fonts.set_window_scale(1.0, Some(1.0));
    local.account.community_profile = open_sheet(&app);
    assert!(
        picker_wanted_names(&app, &local).is_empty(),
        "no font registered"
    );
    let sans = picker_font(&app, COSMETICS_SANS);
    assert!(flaxative_ui::testing::load_name_font(
        &mut local.fonts,
        &sans,
        bytes(SANS, "Cosmetics Sans", 1)
    ));
    let wanted = picker_wanted_names(&app, &local);
    assert_eq!(wanted.len(), 1, "{wanted:?}");
    let (font, name) = &wanted[0];
    assert_eq!(font.url, sans.url);
    assert!(!name.is_empty());
    assert_eq!(
        local.fonts.font_for_name(&sans, name),
        None,
        "not checked yet"
    );
    assert!(flaxative_ui::testing::check_name(
        &mut local.fonts,
        &sans,
        name,
        true
    ));
    assert!(picker_wanted_names(&app, &local).is_empty(), "checked");
    // Closed, nothing is asked for.
    assert!(picker_wanted_names(&app, &Local::default()).is_empty());
}

/// `count` instance banners, "Banner 0" to "Banner {count - 1}", in the catalogue as the
/// server answers it (with Forked's two banners after them).
fn long_catalogue(count: u64) -> App {
    let mut app = listed(true);
    let mut catalogue: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("catalogue");
    catalogue.nameplates = (0..count)
        .map(|index| {
            serde_json::from_value(serde_json::json!({
                "id": (1_560_000_000_000_010_000 + index).to_string(),
                "guild_id": null,
                "name": format!("Banner {index}"),
                "asset": format!("{:08x}", 0x1000_0000 + index),
                "animated": false,
            }))
            .expect("a banner")
        })
        .collect();
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    app
}

/// The still picture of banner `index` of [`long_catalogue`], as the picker asks for it.
fn long_banner(index: u64) -> url::Url {
    let id = 1_560_000_000_000_010_000 + index;
    let hash = format!("{:08x}", 0x1000_0000 + index);
    url::Url::parse(&format!(
        "http://127.0.0.2:4568/media/nameplates/{id}/{hash}.webp?size=320"
    ))
    .expect("a URL")
}

/// Review of PR #1490: with more banners than the decoded cap, the picker asks for the one
/// its sample rows show first, then the tiles near its scroll area (as their sensors say),
/// and leaves the member list behind the sheet some of the cap.
#[test]
fn a_long_picker_asks_for_the_shown_banner_and_the_tiles_in_view() {
    use flaxative_ui::screens::main::media::{
        MAX_STILL_BANNERS, MEMBER_LIST_BANNERS, banners_wanted,
    };
    let app = long_catalogue(60);
    let model = flaxative_ui::screens::main::model(&app);
    let mut local = Local::default();
    local.account.community_profile = open_sheet(&app);
    // Before any tile said it is in view: the first ones, within the sheet's share.
    let first = banners_wanted(&model, &app, &local);
    assert_eq!(first.len(), MAX_STILL_BANNERS - MEMBER_LIST_BANNERS);
    assert_eq!(first[0], long_banner(0));
    assert!(!first.contains(&long_banner(50)));

    // Banner 50 picked: the sample rows show it, so it is asked for first.
    let banner = |index: u64| Snowflake(1_560_000_000_000_010_000 + index);
    let pick = |local: &mut Local, message: Pick| {
        community_profile::update(
            &mut local.account.community_profile,
            Message::Picker(message),
            &app,
        );
    };
    pick(&mut local, Pick::Banner(Some(banner(50))));
    let picked = banners_wanted(&model, &app, &local);
    assert_eq!(picked[0], long_banner(50), "{picked:?}");

    // Scrolled to the end: the tiles there are asked for, those above no more.
    for index in 45..60 {
        pick(&mut local, Pick::TileShown(banner(index)));
    }
    let scrolled = banners_wanted(&model, &app, &local);
    assert_eq!(scrolled[0], long_banner(50));
    for index in 45..60 {
        assert!(scrolled.contains(&long_banner(index)), "banner {index}");
    }
    assert!(!scrolled.contains(&long_banner(0)));
    assert!(scrolled.len() <= MAX_STILL_BANNERS - MEMBER_LIST_BANNERS);

    // A tile scrolled away is not asked for any more.
    pick(&mut local, Pick::TileHidden(banner(45)));
    assert!(!banners_wanted(&model, &app, &local).contains(&long_banner(45)));
}

/// The sheet's tiles say when they come near its scroll area and leave it, which is what
/// [`a_long_picker_asks_for_the_shown_banner_and_the_tiles_in_view`] asks for.
#[test]
fn the_sheets_tiles_say_when_they_are_in_view() {
    use iced::{Event, Point, mouse, window};
    let app = long_catalogue(60);
    let mut state = open_sheet(&app);
    let media = flaxative_ui::screens::main::media::State::default();
    let fonts = LoadedFonts::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 720.0));
    let redraw = Event::Window(window::Event::RedrawRequested(std::time::Instant::now()));
    // Over the sheet's sections (the card is laid out at the window's top left).
    let center = Point::new(300.0, 300.0);
    let banner = |index: u64| Snowflake(1_560_000_000_000_010_000 + index);
    let shown = |messages: &[Message]| -> Vec<Snowflake> {
        messages
            .iter()
            .filter_map(|message| match message {
                Message::Picker(Pick::TileShown(id)) => Some(*id),
                _ => None,
            })
            .collect()
    };
    let hidden = |messages: &[Message]| -> Vec<Snowflake> {
        messages
            .iter()
            .filter_map(|message| match message {
                Message::Picker(Pick::TileHidden(id)) => Some(*id),
                _ => None,
            })
            .collect()
    };
    let card = community_profile::card(&app, &state, &media, &fonts).expect("the sheet");
    let mut frame = harness.frame(card);
    let first = harness.event(&mut frame, center, &redraw);
    let first_shown = shown(&first);
    assert!(first_shown.contains(&banner(0)), "{first:?}");
    assert!(!first_shown.contains(&banner(59)), "{first:?}");
    for message in &first {
        community_profile::update(&mut state, message.clone(), &app);
    }
    assert_eq!(state.picker.in_view.len(), first_shown.len());

    // Scrolled to the end of the banners: the first tiles leave, the last ones come.
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -1200.0 },
    });
    harness.event(&mut frame, center, &wheel);
    let later = Event::Window(window::Event::RedrawRequested(
        std::time::Instant::now() + std::time::Duration::from_millis(16),
    ));
    let scrolled = harness.event(&mut frame, center, &later);
    assert!(hidden(&scrolled).contains(&banner(0)), "{scrolled:?}");
    assert!(shown(&scrolled).contains(&banner(59)), "{scrolled:?}");
}

/// UI review finding 1: the sheet's sample rows, a banner picked, scrolled half under the
/// scroll area's top edge paint nothing above it (over the community's name and the title
/// bar): the frame there is the same with and without the banner's picture.
#[test]
fn a_sample_row_scrolled_half_out_paints_nothing_above_the_scroll_area() {
    use flaxative_ui::images::LoadedImage;
    use iced::{Event, Point, mouse, window};
    let app = long_catalogue(60);
    let mut state = open_sheet(&app);
    let banner = Snowflake(1_560_000_000_000_010_000);
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(banner))),
        &app,
    );
    let fonts = LoadedFonts::default();
    let scene = |picture: bool| {
        let mut media = flaxative_ui::screens::main::media::State::default();
        if picture {
            media.images.insert(
                long_banner(0),
                LoadedImage::Still(image::RgbaImage::from_pixel(
                    320,
                    64,
                    image::Rgba([255, 255, 255, 255]),
                )),
            );
        }
        let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 720.0));
        let card = community_profile::card(&app, &state, &media, &fonts).expect("the sheet");
        let mut frame = harness.frame(card);
        // The scroll area's top: where the community's name starts, before any scroll.
        let top = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == "Forked")
            .map(|(_, bounds)| bounds.y)
            .expect("the community's name");
        let center = Point::new(300.0, 300.0);
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            // The name (20), the gap (16), half a sample row.
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -58.0 },
        });
        harness.event(&mut frame, center, &wheel);
        let redraw = Event::Window(window::Event::RedrawRequested(
            std::time::Instant::now() + std::time::Duration::from_millis(16),
        ));
        harness.event(&mut frame, center, &redraw);
        let pixels = harness.draw(&frame, Point::new(1000.0, 700.0), "sample_scrolled_out");
        (pixels, top)
    };
    let ((with, top), (without, _)) = (scene(true), scene(false));
    assert!(
        top > 20.0,
        "the scroll area starts under the title bar: {top}"
    );
    assert_ne!(with, without, "the banner shows in the scroll area");
    for y in 0..top as usize {
        for x in 0..600 {
            assert_eq!(
                headless::pixel(&with, x, y),
                headless::pixel(&without, x, y),
                "painted above the scroll area at ({x}, {y})"
            );
        }
    }
}

/// UI review finding 10: the save's result is said in the footer, beside the buttons (not at
/// the end of a long scroll area), and a new pick takes it away.
#[test]
fn the_result_line_is_in_the_footer_and_a_new_pick_clears_it() {
    let mut app = long_catalogue(60);
    let mut state = open_sheet(&app);
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(HARBOUR))),
        &app,
    );
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Save), &app);
    let effects = app.apply(CoreEvent::User(actions[0].clone()));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some(*id),
            _ => None,
        })
        .expect("the save");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 403,
            code: Some("NAMEPLATE_BLOCKED_IN_GUILD".to_owned()),
            message: "Blocked".to_owned(),
        },
    });
    assert_eq!(
        cosmetics_picker::status(&app, &state.picker).as_deref(),
        Some(BLOCKED_SAVE)
    );
    {
        let media = flaxative_ui::screens::main::media::State::default();
        let fonts = LoadedFonts::default();
        let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 720.0));
        let mut frame = harness
            .frame(community_profile::card(&app, &state, &media, &fonts).expect("the sheet"));
        let placed = harness.placed(&mut frame);
        let at = |label: &str| {
            placed
                .iter()
                .find(|(text, _)| text == label)
                .map(|(_, bounds)| *bounds)
                .unwrap_or_else(|| panic!("no {label:?} in {placed:?}"))
        };
        let (line, save) = (at(BLOCKED_SAVE), at(cosmetics_picker::SAVE));
        assert!(
            (line.center_y() - save.center_y()).abs() < 12.0,
            "{line:?} beside {save:?}"
        );
        assert!(line.x < save.x);
    }
    // Another pick: the line goes.
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(AURORA))),
        &app,
    );
    assert_eq!(cosmetics_picker::status(&app, &state.picker), None);
}

/// UI review finding 11: a tile's name too long for the tile is cut with an ellipsis to
/// fit it, rather than running into the next tile.
#[test]
fn a_long_tile_name_is_ellipsised() {
    let mut app = listed(true);
    let mut catalogue: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("catalogue");
    let long = "The very long name of a banner here";
    catalogue.nameplates[0].name = long.to_owned();
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    let state = open_sheet(&app);
    let media = flaxative_ui::screens::main::media::State::default();
    let fonts = LoadedFonts::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2000.0));
    let mut frame =
        harness.frame(community_profile::card(&app, &state, &media, &fonts).expect("the sheet"));
    let placed = harness.placed(&mut frame);
    assert!(!placed.iter().any(|(text, _)| text == long), "{placed:?}");
    let (shown, _) = placed
        .iter()
        .find(|(text, _)| text.starts_with("The very") && text.ends_with('…'))
        .unwrap_or_else(|| panic!("no ellipsised name in {placed:?}"));
    let width = flaxative_ui::widgets::inline_flow::measure_text(
        shown,
        flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
        12.0,
    );
    assert!(
        width <= cosmetics_picker::TILE_WIDTH,
        "{shown:?} is {width} wide"
    );
}

/// Spec §5.8 (Charles, 2026-11-27: the preview animates without a hover): the sample rows
/// play the chosen banner's animation: it is asked for once picked, with no hover, and drawn
/// from its first frame (the shell's clock is in `cosmetics_picker_preview.rs`).
#[test]
fn the_sample_rows_animate_without_a_hover() {
    use flaxative_ui::images::{Frame, LoadedImage};
    use flaxative_ui::screens::main::media;
    let mut app = listed(true);
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    let mut local = Local::default();
    local.account.community_profile = open_sheet(&app);
    let pick = |local: &mut Local, message: Pick| {
        community_profile::update(
            &mut local.account.community_profile,
            Message::Picker(message),
            &app,
        );
    };
    pick(&mut local, Pick::Banner(Some(AURORA)));
    let banner =
        preview_banner(&app, &local.account.community_profile.picker, Some(GUILD)).expect("Aurora");
    let animated = banner.animated_1x.clone().expect("Aurora animates");
    let model = flaxative_ui::screens::main::model(&app);
    assert_eq!(local.media.hovered, None);
    assert_eq!(
        media::banners_to_request(&model, &app, &local).1,
        Some(animated.clone())
    );
    // The shell starts it at its clock now.
    local.media.elapsed = Duration::from_secs(5);
    local
        .media
        .follow_preview(Some(animated.clone()), || Duration::from_secs(5));
    let solid =
        |shade: u8| image::RgbaImage::from_pixel(320, 64, image::Rgba([shade, shade, shade, 255]));
    local.media.images.insert(
        animated.clone(),
        LoadedImage::Animated(vec![
            Frame {
                image: solid(10),
                delay: Duration::from_millis(100),
            },
            Frame {
                image: solid(20),
                delay: Duration::from_millis(100),
            },
        ]),
    );
    let first = local
        .media
        .images
        .picture(&animated)
        .expect("loaded")
        .frame_at(Duration::ZERO)
        .clone();
    let fonts = LoadedFonts::default();
    let cx = cosmetics_picker::Context {
        app: &app,
        guild: Some(GUILD),
        state: &local.account.community_profile.picker,
        media: &local.media,
        fonts: Some(&fonts),
    };
    assert_eq!(
        cosmetics_picker::sample_picture(cx).map(|handle| handle.id()),
        Some(first.id())
    );
}

/// UI review finding 17: "Save" with nothing picked and the Profile card's "Use in all my
/// communities" with nothing picked are disabled.
#[test]
fn save_and_use_everywhere_are_disabled_with_nothing_picked() {
    let app = listed(true);
    let mut state = cosmetics_picker::State::default();
    assert!(!cosmetics_picker::can_save(&state, &app, Some(GUILD)));
    assert!(!cosmetics_picker::can_use_everywhere(&state, &app, None));
    cosmetics_picker::update(&mut state, Pick::Banner(Some(AURORA)), &app, Some(GUILD));
    assert!(cosmetics_picker::can_save(&state, &app, Some(GUILD)));
    assert!(cosmetics_picker::can_use_everywhere(&state, &app, None));
}

/// UI review finding 13: the sheet's community or the capability goes while it is open:
/// the sheet closes and forgets its draft, so it never reopens by itself with it.
#[test]
fn losing_the_capability_closes_the_sheet_for_good() {
    let app = listed(true);
    let mut state = open_sheet(&app);
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(AURORA))),
        &app,
    );
    community_profile::sync(&mut state, &app);
    assert_eq!(community_profile::model(&app, &state), Some(GUILD));
    let without = listed(false);
    community_profile::sync(&mut state, &without);
    assert_eq!(state, State::default());
    // The capability back: no sheet.
    assert_eq!(community_profile::model(&app, &state), None);
}

/// The wait a 429 names, said rounded up (2026-11-27): under 5 s "in a few seconds", up to
/// 90 s in seconds, up to 90 minutes in minutes, then in hours.
#[test]
fn the_wait_is_said_rounded_up() {
    use cosmetics_picker::try_again_in;
    let ms = Duration::from_millis;
    let s = Duration::from_secs;
    for (wait, said) in [
        (s(0), "in a few seconds"),
        (s(1), "in a few seconds"),
        (s(4), "in a few seconds"),
        (ms(4_001), "in 5 seconds"),
        (s(5), "in 5 seconds"),
        (s(59), "in 59 seconds"),
        (s(60), "in 60 seconds"),
        (s(89), "in 89 seconds"),
        (s(90), "in 90 seconds"),
        (ms(90_001), "in 2 minutes"),
        (s(91), "in 2 minutes"),
        (s(600), "in 10 minutes"),
        (s(601), "in 11 minutes"),
        (s(3_600), "in 60 minutes"),
        (s(5_400), "in 90 minutes"),
        (s(5_401), "in 2 hours"),
        (s(86_400), "in 24 hours"),
        (Duration::MAX, &format!("in {} hours", u64::MAX / 3_600 + 1)),
    ] {
        assert_eq!(try_again_in(wait), said, "{wait:?}");
    }
    assert_eq!(
        cosmetics_picker::rate_limited_text(Some(s(40))),
        "You're doing that too often. Try again in 40 seconds."
    );
    assert_eq!(
        cosmetics_picker::rate_limited_text(Some(s(357))),
        "You're doing that too often. Try again in 6 minutes."
    );
    assert_eq!(
        cosmetics_picker::rate_limited_text(Some(Duration::ZERO)),
        cosmetics_picker::RATE_LIMIT_OVER
    );
    assert_eq!(
        cosmetics_picker::rate_limited_text(None),
        cosmetics_picker::RATE_LIMITED_SAVE
    );
    assert_eq!(
        cosmetics_picker::RATE_LIMITED_SAVE,
        "You're doing that too often. Try again in a moment."
    );
}

/// The store's (and the UI's) clock at `ms` past 2026-11-27T12:00:00Z.
fn clock_at(app: &mut App, ms: i64) {
    let start = fluxer_proto::Timestamp::from_unix_millis(1_795_780_800_000).expect("time");
    let at = fluxer_proto::Timestamp::from_unix_millis(start.unix_millis() + ms).expect("time");
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(at));
}

/// The cosmetics request among `effects`.
fn the_request(effects: &[Effect]) -> flaxative_core::EffectId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some(*id),
            _ => None,
        })
        .expect("the request")
}

/// "Use in all communities" refused with a 429 on the sheet says how long to wait, counted
/// from the refusal each time the sheet is drawn; the button stays (the server judges).
#[test]
fn a_rate_limited_save_on_the_sheet_says_how_long() {
    let mut app = listed(true);
    clock_at(&mut app, 0);
    let mut state = open_sheet(&app);
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(HARBOUR))),
        &app,
    );
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Everywhere), &app);
    let effects = app.apply(CoreEvent::User(actions[0].clone()));
    app.apply(CoreEvent::EffectFailed {
        id: the_request(&effects),
        error: CoreError::RateLimited {
            retry_after: Duration::from_millis(357_500),
        },
    });
    let six = "You're doing that too often. Try again in 6 minutes.";
    assert_eq!(
        cosmetics_picker::status(&app, &state.picker).as_deref(),
        Some(six)
    );
    assert!(
        sheet_texts(&app, &state, &LoadedFonts::default())
            .iter()
            .any(|text| text == six)
    );
    // Five minutes on, the same message says what is left.
    clock_at(&mut app, 300_000);
    assert_eq!(
        cosmetics_picker::status(&app, &state.picker).as_deref(),
        Some("You're doing that too often. Try again in 58 seconds.")
    );
    clock_at(&mut app, 357_500);
    assert_eq!(
        cosmetics_picker::status(&app, &state.picker).as_deref(),
        Some(cosmetics_picker::RATE_LIMIT_OVER)
    );
    // The buttons stay enabled while the wait runs: "Use in all communities" sends again.
    clock_at(&mut app, 1_000);
    assert!(cosmetics_picker::can_save(&state.picker, &app, Some(GUILD)));
    assert!(cosmetics_picker::can_use_everywhere(
        &state.picker,
        &app,
        Some(GUILD)
    ));
    let again = community_profile::update(&mut state, Message::Picker(Pick::Everywhere), &app);
    assert_eq!(again.len(), 1);

    // A 429 without a wait says the sentence of before.
    let effects = app.apply(CoreEvent::User(again[0].clone()));
    app.apply(CoreEvent::EffectFailed {
        id: the_request(&effects),
        error: CoreError::RateLimited {
            retry_after: Duration::ZERO,
        },
    });
    assert_eq!(
        cosmetics_picker::status(&app, &state.picker).as_deref(),
        Some(cosmetics_picker::RATE_LIMITED_SAVE)
    );
}

/// An instance limit of 0 (403 `MISSING_PERMISSIONS`) says the server's message.
#[test]
fn a_limit_of_zero_says_the_servers_message_on_the_sheet() {
    let message = "You don't have the permissions required to perform this action.";
    let mut app = listed(true);
    let mut state = open_sheet(&app);
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(HARBOUR))),
        &app,
    );
    for pick in [Pick::Save, Pick::Everywhere] {
        let actions = community_profile::update(&mut state, Message::Picker(pick), &app);
        let effects = app.apply(CoreEvent::User(actions[0].clone()));
        app.apply(CoreEvent::EffectFailed {
            id: the_request(&effects),
            error: CoreError::Http {
                status: 403,
                code: Some("MISSING_PERMISSIONS".to_owned()),
                message: message.to_owned(),
            },
        });
        assert_eq!(
            cosmetics_picker::status(&app, &state.picker).as_deref(),
            Some(message)
        );
    }
}

/// Settings → Profile's "Name style" card says the wait the same way.
#[test]
fn the_profile_card_says_how_long_to_wait() {
    let mut app = listed(true);
    clock_at(&mut app, 0);
    on_profile(&mut app);
    let mut state = profile::State::default();
    profile::sync(&mut state, &app);
    profile::update(
        &mut state,
        profile::Message::NameStyle(Pick::Banner(Some(Snowflake(DUNES.0)))),
        &app,
    );
    let profile::Outcome::Action(action) = profile::update(
        &mut state,
        profile::Message::NameStyle(Pick::Everywhere),
        &app,
    ) else {
        panic!("not an action");
    };
    let effects = app.apply(CoreEvent::User(action));
    app.apply(CoreEvent::EffectFailed {
        id: the_request(&effects),
        error: CoreError::RateLimited {
            retry_after: Duration::from_secs(40),
        },
    });
    let forty = "You're doing that too often. Try again in 40 seconds.";
    assert_eq!(
        cosmetics_picker::status(&app, &state.name_style).as_deref(),
        Some(forty)
    );
    assert!(
        profile_texts(&app, &state, &Local::default())
            .iter()
            .any(|text| text == forty)
    );
    clock_at(&mut app, 36_500);
    assert_eq!(
        cosmetics_picker::status(&app, &state.name_style).as_deref(),
        Some("You're doing that too often. Try again in a few seconds.")
    );
}

/// "Use in all communities" of `banner`, answered with `hidden` communities not showing it: the
/// status line the sheet then shows (#1541).
fn everywhere_status(banner: Snowflake, applied: u32, hidden: u32) -> Option<String> {
    let mut app = listed(true);
    let mut state = open_sheet(&app);
    community_profile::update(
        &mut state,
        Message::Picker(Pick::Banner(Some(banner))),
        &app,
    );
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Everywhere), &app);
    let effects: Vec<Effect> = actions
        .iter()
        .flat_map(|action| app.apply(CoreEvent::User(action.clone())))
        .collect();
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some(*id),
            _ => None,
        })
        .expect("the request");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsEverywhere {
        id,
        accepted: serde_json::from_value(serde_json::json!({
            "guild_count": applied, "skipped_count": 0, "hidden_count": hidden
        }))
        .expect("accepted"),
    }));
    cosmetics_picker::status(&app, &state.picker)
}

/// The fork counts in `hidden_count` the other communities that hide banners from other
/// communities when a community's banner goes everywhere (#1541): the line says so, singular
/// and plural; an instance banner is never hidden.
#[test]
fn everywhere_line_says_what_hides_a_community_banner() {
    assert_eq!(
        everywhere_status(HARBOUR, 5, 1).as_deref(),
        Some("Applied in 5 communities. 1 doesn't show banners from other communities.")
    );
    assert_eq!(
        everywhere_status(HARBOUR, 5, 2).as_deref(),
        Some("Applied in 5 communities. 2 don't show banners from other communities.")
    );
    assert_eq!(
        everywhere_status(HARBOUR, 5, 0).as_deref(),
        Some("Applied in 5 communities.")
    );
    assert_eq!(
        everywhere_status(AURORA, 5, 0).as_deref(),
        Some("Applied in 5 communities.")
    );
}

/// The words for each kind, as the sheet and the Profile card build them.
#[test]
fn everywhere_line_wording_per_kind() {
    use cosmetics_picker::{HiddenKind, everywhere_text_hidden_by};
    assert_eq!(
        everywhere_text_hidden_by(12, 0, 1, HiddenKind::Personal),
        "Applied in 12 communities. 1 doesn't show members' own banners; your banner below shows there."
    );
    assert_eq!(
        everywhere_text_hidden_by(12, 0, 2, HiddenKind::Personal),
        "Applied in 12 communities. 2 don't show members' own banners; your banner below shows there."
    );
    assert_eq!(
        everywhere_text_hidden_by(12, 1, 3, HiddenKind::OtherCommunity),
        "Applied in 12 communities. 1 community blocks this banner and was skipped. 3 don't show banners from other communities."
    );
    // Nothing applied: nothing to say about hiding.
    assert_eq!(
        everywhere_text_hidden_by(0, 2, 0, HiddenKind::OtherCommunity),
        cosmetics_picker::everywhere_text(0, 2)
    );
}
