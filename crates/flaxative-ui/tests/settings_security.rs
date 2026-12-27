//! Account → Security, Settings → Devices and Settings → Authorized apps (Settings plan
//! Task 16; spec §8.4, §8.5, §8.7, rows 30–36): the section's three cards, the authenticator
//! app's modals with the QR code, the backup codes, the passkey list, the "Manage" rows and
//! the two pages with their confirms and details.
//!
//! The store is a real one (the machines are Settings 13's): what a message does is checked
//! as the `SecurityAction` it becomes and, applied, as the requests and the state it leaves;
//! what is drawn is read from a headless frame. Every value is a fixture's made-up one.

use flaxative_core::effect::ApiRequest;
use flaxative_core::settings::security::{SecurityAction, TotpModal};
use flaxative_core::settings::{Private, SettingsAction};
use flaxative_core::{ApiResult, App, CoreEvent, Effect, SettingsTab, UserAction};
use flaxative_ui::screens::settings::{
    self, Message, Outcome, Panel, State, authorized_apps, backup_codes_modal, devices, security,
    totp_modal,
};
use flaxative_ui::widgets::qr;
use fluxer_proto::Snowflake;
use fluxer_proto::models::{
    AuthSession, AuthenticatorType, BackupCodes, OAuth2Authorization, Passkey,
};
use secrecy::{ExposeSecret, SecretString};

mod common;
mod headless;
use common::{app_with_history, user};
use headless::Harness;

const SESSIONS: &str = include_str!("../../../fixtures/rest/account/sessions.json");
const PASSKEYS: &str = include_str!("../../../fixtures/rest/account/passkeys.json");
const AUTHORIZATIONS: &str = include_str!("../../../fixtures/rest/account/authorizations.json");
const BACKUP_CODES: &str = include_str!("../../../fixtures/rest/account/backup_codes.json");
/// A made-up `otpauth` text, as the runtime answers (the fixture user's address, a secret
/// that is visibly not one).
const OTPAUTH: &str =
    "otpauth://totp/Fluxer:charlie@example.com?secret=EXAMPLETOTPSECRET&issuer=Fluxer";
const KEY: &str = "EXAMPLETOTPSECRET";
const APP_ONE: Snowflake = Snowflake(1_533_494_601_170_563_080);

/// Logged in on a username instance (the owner's), the clock stopped.
fn app() -> App {
    let mut app = app_with_history(Vec::new());
    app.session.username_sign_in = true;
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            fluxer_proto::Timestamp::from_unix_millis(1_795_860_000_000).expect("a time"),
        ));
    app
}

fn sessions() -> Vec<AuthSession> {
    serde_json::from_str(SESSIONS).expect("sessions fixture")
}

fn passkeys() -> Vec<Passkey> {
    serde_json::from_str(PASSKEYS).expect("passkeys fixture")
}

fn authorizations() -> Vec<OAuth2Authorization> {
    serde_json::from_str(AUTHORIZATIONS).expect("authorizations fixture")
}

fn backup_codes() -> BackupCodes {
    serde_json::from_str(BACKUP_CODES).expect("backup codes fixture")
}

/// What the shell did with one message: the effects of the actions, what was copied.
#[derive(Default)]
struct Done {
    effects: Vec<Effect>,
    actions: Vec<UserAction>,
    copied: Option<String>,
}

/// Runs `message` as the shell does: the screen's state, then the store, then the sync.
fn act(app: &mut App, state: &mut State, message: Message) -> Done {
    settings::apply_local(state, &message);
    let mut done = Done::default();
    let actions = match settings::update_with(state, message, app) {
        Outcome::Action(action) => vec![action],
        Outcome::Actions(actions) => actions,
        Outcome::Copy(text) => {
            done.copied = Some(text);
            Vec::new()
        }
        // A secret (the backup codes) is copied the same way, cleared later (#1469).
        Outcome::CopySecret(secret) => {
            done.copied = Some(secrecy::ExposeSecret::expose_secret(&secret).to_owned());
            Vec::new()
        }
        _ => Vec::new(),
    };
    for action in actions {
        done.actions.push(action.clone());
        done.effects.extend(app.apply(CoreEvent::User(action)));
    }
    let _ = settings::sync(state, app);
    done
}

fn sec(message: security::Message) -> Message {
    Message::Security(message)
}

fn requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

/// The texts of the settings screen with `state`.
fn texts(app: &App, state: &State) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(app, state));
    harness.texts(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

/// Account opened (passkeys asked for), their answer in.
fn on_account(app: &mut App) {
    user(
        app,
        UserAction::OpenSettings(Some(SettingsTab::AccountSecurity)),
    );
    app.apply(CoreEvent::Api(ApiResult::Passkeys(passkeys())));
}

fn with_totp(app: &mut App) {
    let mut me = app.session.user().expect("logged in").clone();
    me.mfa_enabled = true;
    me.authenticator_types = vec![AuthenticatorType::Totp];
    app.apply(CoreEvent::Gateway(fluxer_proto::GatewayEvent::UserUpdate(
        Box::new(me),
    )));
}

fn security_model(app: &App) -> security::SecurityModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Security(model) => Some(*model),
            _ => None,
        })
        .expect("the Security section")
}

/// Set-up opened and the runtime's answer in.
fn set_up(app: &mut App, state: &mut State) {
    act(app, state, sec(security::Message::SetUpTotp));
    app.apply(CoreEvent::Api(ApiResult::TotpSecretPrepared {
        otpauth: SecretString::from(OTPAUTH),
    }));
    let _ = settings::sync(state, app);
}

/// The headless frame's pixels of the code of `text`, alone at the window's corner.
fn draw_code(text: &str) -> Vec<u8> {
    let mut harness = Harness::new();
    let element: flaxative_ui::Element<'_, ()> = qr::qr(text).expect("the text fits a code");
    let frame = harness.frame(element);
    harness.draw(&frame, iced::Point::ORIGIN, "qr")
}

#[test]
fn qr_modules_match_the_crate_for_a_known_text() {
    let code = qrcode::QrCode::new(OTPAUTH.as_bytes()).expect("a code");
    let width = code.width();
    let modules = qr::Modules::encode(OTPAUTH).expect("a code");
    assert_eq!(modules.width(), width);
    let pixels = draw_code(OTPAUTH);
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a code is at most 177 modules wide; the centres are small positive pixels"
    )]
    let centre = |index: usize| -> usize {
        let edge = |i: usize| (i as f32 * qr::CODE_SIZE / width as f32).round();
        (qr::PADDING + f32::midpoint(edge(index), edge(index + 1))) as usize
    };
    for y in 0..width {
        for x in 0..width {
            let dark = code[(x, y)] == qrcode::Color::Dark;
            assert_eq!(modules.is_dark(x, y), dark, "module {x},{y}");
            let [r, g, b, _] = headless::pixel(&pixels, centre(x), centre(y));
            let drawn_dark = u16::from(r) + u16::from(g) + u16::from(b) < 3 * 128;
            assert_eq!(drawn_dark, dark, "the pixel of module {x},{y}");
        }
    }
    // The plate is white around the code.
    assert_eq!(headless::pixel(&pixels, 4, 60), [255, 255, 255, 255]);
    // Debug never shows the modules.
    assert_eq!(format!("{modules:?}"), "Modules");
}

#[test]
fn qr_is_a_canvas_and_never_an_image_handle() {
    // The widget and the modal that uses it draw quads: no image handle, no file, no cache.
    for path in [
        "src/widgets/qr.rs",
        "src/screens/settings/totp_modal.rs",
        "src/screens/settings/security.rs",
    ] {
        let source =
            std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
                .expect("the source");
        for needle in [
            "image::Handle",
            "Handle::from",
            "widget::image",
            "Images",
            "cache",
        ] {
            let code: String = source
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .collect();
            assert!(!code.contains(needle), "{path} uses {needle}");
        }
    }
    // The set-up modal draws the code (dark modules inside the white plate) from the store's
    // text, and nothing of it is left once the modal closes.
    let mut app = app();
    let mut state = State::default();
    on_account(&mut app);
    set_up(&mut app, &mut state);
    let texts = texts(&app, &state);
    assert!(has(&texts, totp_modal::SCAN_THE_QR_CODE), "{texts:?}");
    act(
        &mut app,
        &mut state,
        sec(security::Message::Totp(totp_modal::Message::Close)),
    );
    assert!(app.user_settings.security.totp.is_none());
    assert!(state.security.is_empty());
    assert!(totp_modal::model(&app, &state.security).is_none());
}

#[test]
fn setup_key_is_grouped_and_copyable() {
    let mut app = app();
    let mut state = State::default();
    on_account(&mut app);
    let done = act(&mut app, &mut state, sec(security::Message::SetUpTotp));
    assert!(
        done.actions.iter().any(|action| matches!(
            action,
            UserAction::Settings(SettingsAction::Security(SecurityAction::OpenTotpSetup))
        )),
        "{:?}",
        done.actions
    );
    // Before the runtime answered: no key, no code.
    let before = texts(&app, &state);
    assert!(has(&before, totp_modal::SET_UP_AUTHENTICATOR_APP));
    assert!(!has(&before, totp_modal::SETUP_KEY));
    app.apply(CoreEvent::Api(ApiResult::TotpSecretPrepared {
        otpauth: SecretString::from(OTPAUTH),
    }));
    let after = texts(&app, &state);
    assert!(has(&after, totp_modal::SETUP_KEY), "{after:?}");
    assert!(has(&after, "EXAM PLET OTPS ECRE T"), "{after:?}");
    // "Copy" puts the key on the clipboard, as the app takes it, and only on the press.
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::Totp(totp_modal::Message::CopyKey)),
    );
    assert_eq!(done.copied.as_deref(), Some(KEY));
    assert!(done.actions.is_empty());
}

#[test]
fn code_field_takes_six_digits() {
    let mut app = app();
    let mut state = State::default();
    on_account(&mut app);
    set_up(&mut app, &mut state);
    let input = |typed: &str| {
        sec(security::Message::Totp(totp_modal::Message::Input(
            typed.to_owned(),
        )))
    };
    act(&mut app, &mut state, input("12a 3456789"));
    assert_eq!(state.security.code(), "123456");
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::Totp(totp_modal::Message::Submit)),
    );
    let sent = requests(&done.effects);
    assert!(
        matches!(sent.as_slice(), [ApiRequest::EnableTotp { code, .. }] if code.expose_secret() == "123456"),
        "{sent:?}"
    );
    // A wrong code keeps the modal and the code, with the store's text under the field.
    let id = done
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the request's id");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: flaxative_core::CoreError::Http {
            status: 400,
            code: Some("INVALID_CODE".to_owned()),
            message: "Invalid code.".to_owned(),
        },
    });
    let _ = settings::sync(&mut state, &app);
    assert!(matches!(
        app.user_settings.security.totp,
        Some(TotpModal::Setup(_))
    ));
    assert_eq!(state.security.code(), "123456");
    assert!(has(&texts(&app, &state), "Invalid code."));
    // Neither the screen's state nor the messages print the code.
    assert!(!format!("{state:?}").contains("123456"));
    assert!(!format!("{:?}", input("123456")).contains("123456"));
}

#[test]
fn backup_codes_are_shown_once_with_copy() {
    let mut app = app();
    let mut state = State::default();
    on_account(&mut app);
    set_up(&mut app, &mut state);
    app.apply(CoreEvent::Api(ApiResult::TotpEnabled(backup_codes())));
    let _ = settings::sync(&mut state, &app);
    // The set-up modal is gone with its code; the codes are shown.
    assert!(app.user_settings.security.totp.is_none());
    assert!(state.security.is_empty());
    let shown = texts(&app, &state);
    assert!(has(&shown, backup_codes_modal::BACKUP_CODES), "{shown:?}");
    // The ten codes in two columns (drawn as rich text, for the struck-through used one).
    let codes = backup_codes_modal::model(&app).expect("the codes are shown");
    assert_eq!(codes.codes.len(), 10);
    assert_eq!(codes.codes[0].code, "test-0001");
    assert!(codes.codes[2].consumed && !codes.codes[0].consumed);
    assert!(
        !has(&shown, "Download"),
        "the codes are never written to disk"
    );
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::BackupCodes(
            backup_codes_modal::Message::Copy,
        )),
    );
    let copied = done.copied.expect("Copy hands the codes to the clipboard");
    assert_eq!(copied.lines().count(), 10);
    assert!(copied.starts_with("test-0001\ntest-0002\n"));
    // Closing drops them: they are not drawn again.
    act(
        &mut app,
        &mut state,
        sec(security::Message::BackupCodes(
            backup_codes_modal::Message::Close,
        )),
    );
    assert!(app.user_settings.security.backup_codes.is_none());
    assert!(backup_codes_modal::model(&app).is_none());
    assert!(!has(
        &texts(&app, &state),
        backup_codes_modal::USE_THESE_CODES
    ));
}

#[test]
fn turn_off_asks_for_a_code() {
    let mut app = app();
    let mut state = State::default();
    with_totp(&mut app);
    on_account(&mut app);
    let model = security_model(&app);
    assert!(model.totp_on && model.backup_codes);
    let page = texts(&app, &state);
    assert!(has(&page, security::TURN_OFF) && !has(&page, security::SET_UP));
    assert!(has(&page, security::VIEW_CODES));
    act(&mut app, &mut state, sec(security::Message::TurnOffTotp));
    assert!(matches!(
        app.user_settings.security.totp,
        Some(TotpModal::Disable(_))
    ));
    let modal = texts(&app, &state);
    assert!(
        has(&modal, totp_modal::REMOVE_AUTHENTICATOR_APP),
        "{modal:?}"
    );
    assert!(has(&modal, totp_modal::CODE) && has(&modal, totp_modal::DISABLE_HELPER));
    // A backup code is taken as typed.
    act(
        &mut app,
        &mut state,
        sec(security::Message::Totp(totp_modal::Message::Input(
            "test-0001".to_owned(),
        ))),
    );
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::Totp(totp_modal::Message::Submit)),
    );
    let sent = requests(&done.effects);
    assert!(
        matches!(sent.as_slice(), [ApiRequest::DisableTotp { code, .. }] if code.expose_secret() == "test-0001"),
        "{sent:?}"
    );
}

#[test]
fn passkey_rows_rename_and_delete() {
    let mut app = app();
    let mut state = State::default();
    on_account(&mut app);
    let model = security_model(&app);
    assert_eq!(model.passkeys.len(), 2);
    let page = texts(&app, &state);
    assert!(has(&page, "Example security key") && has(&page, "Example phone"));
    assert!(
        page.iter()
            .any(|text| text.starts_with("Added ") && text.ends_with(", never used")),
        "{page:?}"
    );
    assert!(page.iter().filter(|text| *text == security::RENAME).count() == 2);
    assert!(page.iter().filter(|text| *text == security::DELETE).count() == 2);
    // Rename: the modal, the name typed, "Save" sends it through the identity check.
    let id = Private("EXAMPLE-CREDENTIAL-ID-1".to_owned());
    act(
        &mut app,
        &mut state,
        sec(security::Message::RenamePasskey(id.clone())),
    );
    assert!(has(&texts(&app, &state), security::NAME_PASSKEY));
    act(
        &mut app,
        &mut state,
        sec(security::Message::PasskeyNameInput(
            "Example key".to_owned(),
        )),
    );
    assert_eq!(state.security.passkey_name(), "Example key");
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::SavePasskeyName),
    );
    assert!(
        matches!(requests(&done.effects).as_slice(), [ApiRequest::RenamePasskey { name, .. }] if name.0 == "Example key"),
        "{:?}",
        done.effects
    );
    app.apply(CoreEvent::Api(ApiResult::PasskeyRenamed { id: id.clone() }));
    let _ = settings::sync(&mut state, &app);
    assert!(
        state.security.is_empty(),
        "the name is dropped with its modal"
    );
    assert!(has(&texts(&app, &state), "Example key"));
    // Delete asks first, naming the passkey.
    act(
        &mut app,
        &mut state,
        sec(security::Message::DeletePasskey(id)),
    );
    let confirm = texts(&app, &state);
    assert!(
        has(
            &confirm,
            "Are you sure you want to delete the passkey Example key?"
        ),
        "{confirm:?}"
    );
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::ConfirmDeletePasskey),
    );
    assert!(matches!(
        requests(&done.effects).as_slice(),
        [ApiRequest::DeletePasskey { .. }]
    ));
}

#[test]
fn no_add_passkey_button_but_the_sentence() {
    let mut app = app();
    on_account(&mut app);
    let page = texts(&app, &State::default());
    assert!(has(
        &page,
        flaxative_core::settings::security::ADD_PASSKEYS_IN_WEB_APP
    ));
    assert!(!has(&page, "Add passkey"), "{page:?}");
}

#[test]
fn no_passkey_second_factor_switch() {
    let mut app = app();
    with_totp(&mut app);
    on_account(&mut app);
    let page = texts(&app, &State::default());
    assert!(
        !page
            .iter()
            .any(|text| text.contains("Require a passkey") || text.contains("Ask for a passkey")),
        "{page:?}"
    );
}

#[test]
fn manage_rows_open_the_pages() {
    let mut app = app();
    let mut state = State::default();
    on_account(&mut app);
    let page = texts(&app, &state);
    assert_eq!(
        page.iter().filter(|text| *text == security::MANAGE).count(),
        2
    );
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::Manage(SettingsTab::Devices)),
    );
    assert_eq!(app.ui.settings, Some(SettingsTab::Devices));
    assert!(matches!(
        requests(&done.effects).as_slice(),
        [ApiRequest::FetchSessions]
    ));
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::Manage(SettingsTab::AuthorizedApps)),
    );
    assert_eq!(app.ui.settings, Some(SettingsTab::AuthorizedApps));
    assert!(matches!(
        requests(&done.effects).as_slice(),
        [ApiRequest::FetchAuthorizations]
    ));
}

fn on_devices(app: &mut App) {
    user(app, UserAction::OpenSettings(Some(SettingsTab::Devices)));
    app.apply(CoreEvent::Api(ApiResult::Sessions(sessions())));
}

fn devices_model(app: &App) -> devices::DevicesModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Devices(model) => Some(*model),
            _ => None,
        })
        .expect("the Devices page")
}

#[test]
fn current_device_has_no_revoke() {
    let mut app = app();
    on_devices(&mut app);
    let model = devices_model(&app);
    let current = model.current.as_ref().expect("the current device");
    assert!(current.current);
    assert_eq!(current.title, ["Aurora"]);
    assert_eq!(
        current.meta.as_deref(),
        Some("Exampleville, Example Region, Exampleland")
    );
    assert_eq!(model.others.len(), 2);
    assert_eq!(model.others[0].title, ["Android", "Fluxer"]);
    assert!(model.others[0].mobile);
    assert_eq!(model.others[1].title, [devices::UNKNOWN]);
    // One "Revoke device" (an X) per other device: the page's buttons are the info and X
    // of each card; revoking the current one is not offered by the store either.
    let mut state = State::default();
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::Devices(devices::Message::Revoke(
            Private("EXAMPLE-SESSION-HASH-1".to_owned()),
        ))),
    );
    assert!(
        app.user_settings.security.sign_out.is_none(),
        "{:?}",
        done.effects
    );
    // The details of the current device: "Current session", the made-up address.
    act(
        &mut app,
        &mut state,
        sec(security::Message::Devices(devices::Message::Details(
            Private("EXAMPLE-SESSION-HASH-1".to_owned()),
        ))),
    );
    let details = texts(&app, &state);
    assert!(has(&details, devices::DEVICE_DETAILS), "{details:?}");
    assert!(has(&details, devices::CURRENT_SESSION) && has(&details, "198.51.100.7"));
    assert!(!format!("{state:?}").contains("EXAMPLE-SESSION-HASH"));
}

#[test]
fn selecting_devices_shows_sign_out_n() {
    let mut app = app();
    let mut state = State::default();
    on_devices(&mut app);
    act(
        &mut app,
        &mut state,
        sec(security::Message::Devices(devices::Message::Toggle(
            Private("EXAMPLE-SESSION-HASH-2".to_owned()),
        ))),
    );
    let model = devices_model(&app);
    assert_eq!(model.selected, 1);
    assert!(model.others[0].selected);
    let page = texts(&app, &state);
    assert!(has(&page, "Sign out 1 device"), "{page:?}");
    assert!(!has(&page, devices::SIGN_OUT_ALL_OTHER_DEVICES));
    act(
        &mut app,
        &mut state,
        sec(security::Message::Devices(
            devices::Message::SignOutSelected,
        )),
    );
    let confirm = texts(&app, &state);
    assert!(
        has(&confirm, &devices::sign_out_description(1)),
        "{confirm:?}"
    );
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::Devices(devices::Message::ConfirmSignOut)),
    );
    assert!(
        matches!(requests(&done.effects).as_slice(), [ApiRequest::LogoutSessions { session_id_hashes, .. }] if session_id_hashes.0 == ["EXAMPLE-SESSION-HASH-2"]),
        "{:?}",
        done.effects
    );
}

#[test]
fn sign_out_all_only_with_two_or_more_others() {
    let mut app = app();
    let mut state = State::default();
    on_devices(&mut app);
    assert!(has(
        &texts(&app, &state),
        devices::SIGN_OUT_ALL_OTHER_DEVICES
    ));
    act(
        &mut app,
        &mut state,
        sec(security::Message::Devices(devices::Message::SignOutAll)),
    );
    assert!(has(&texts(&app, &state), "Sign out 2 devices"));
    act(
        &mut app,
        &mut state,
        sec(security::Message::Devices(devices::Message::CancelSignOut)),
    );
    // One other device: no "Sign out all other devices".
    let mut two = sessions();
    two.truncate(2);
    app.apply(CoreEvent::Api(ApiResult::Sessions(two)));
    assert!(!has(
        &texts(&app, &state),
        devices::SIGN_OUT_ALL_OTHER_DEVICES
    ));
}

fn on_apps(app: &mut App) {
    user(
        app,
        UserAction::OpenSettings(Some(SettingsTab::AuthorizedApps)),
    );
    app.apply(CoreEvent::Api(ApiResult::Authorizations(authorizations())));
}

#[test]
fn app_scopes_have_the_originals_descriptions() {
    assert_eq!(
        authorized_apps::scope_description("identify"),
        Some("Access your basic profile information (username, avatar, etc.)")
    );
    assert_eq!(
        authorized_apps::scope_description("email"),
        Some("View your email address")
    );
    assert_eq!(
        authorized_apps::scope_description("guilds"),
        Some("View the communities you are a member of")
    );
    assert_eq!(
        authorized_apps::scope_description("connections"),
        Some("View your connected accounts")
    );
    assert_eq!(
        authorized_apps::scope_description("bot"),
        Some("Add a bot to a community with requested permissions")
    );
    assert_eq!(
        authorized_apps::scope_description("applications.commands"),
        None
    );
    let mut app = app();
    let mut state = State::default();
    on_apps(&mut app);
    let page = texts(&app, &state);
    assert!(
        has(&page, "Example App") && has(&page, "Authorized on Sep 15, 2026"),
        "{page:?}"
    );
    act(
        &mut app,
        &mut state,
        sec(security::Message::Apps(
            authorized_apps::Message::Permissions(APP_ONE),
        )),
    );
    let modal = texts(&app, &state);
    assert!(has(&modal, "Permissions for Example App"), "{modal:?}");
    assert!(has(&modal, "identify") && has(&modal, "View the communities you are a member of"));
}

#[test]
fn revoke_all_confirms() {
    let mut app = app();
    let mut state = State::default();
    on_apps(&mut app);
    assert!(has(&texts(&app, &state), authorized_apps::REVOKE_ALL_APPS));
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::Apps(authorized_apps::Message::RevokeAll)),
    );
    assert!(
        requests(&done.effects).is_empty(),
        "nothing before the confirm"
    );
    let confirm = texts(&app, &state);
    assert!(has(&confirm, "Revoke 2 apps"), "{confirm:?}");
    assert!(has(&confirm, &authorized_apps::revoke_description(2)));
    let done = act(
        &mut app,
        &mut state,
        sec(security::Message::Apps(
            authorized_apps::Message::ConfirmRevoke,
        )),
    );
    assert!(
        matches!(requests(&done.effects).as_slice(), [ApiRequest::RevokeAuthorizations { application_ids }] if application_ids.len() == 2),
        "{:?}",
        done.effects
    );
    // Ticked ones: "Revoke 1 app".
    let mut app = self::app();
    let mut state = State::default();
    on_apps(&mut app);
    act(
        &mut app,
        &mut state,
        sec(security::Message::Apps(authorized_apps::Message::Toggle(
            APP_ONE,
        ))),
    );
    assert!(has(&texts(&app, &state), "Revoke 1 app"));
}

#[test]
fn the_screens_debug_holds_no_personal_value() {
    let mut app = app();
    let mut state = State::default();
    on_account(&mut app);
    act(
        &mut app,
        &mut state,
        sec(security::Message::RenamePasskey(Private(
            "EXAMPLE-CREDENTIAL-ID-1".to_owned(),
        ))),
    );
    act(
        &mut app,
        &mut state,
        sec(security::Message::PasskeyNameInput(
            "Example key".to_owned(),
        )),
    );
    on_devices(&mut app);
    on_apps(&mut app);
    let printed = format!(
        "{state:?} {:?} {:?}",
        settings::model(&app),
        sec(security::Message::PasskeyNameInput(
            "Example key".to_owned()
        ))
    );
    for value in [
        "Example key",
        "EXAMPLE-CREDENTIAL-ID",
        "EXAMPLE-SESSION-HASH",
        "198.51.100",
        "Exampleville",
        "Example App",
        "Example Bot",
    ] {
        assert!(!printed.contains(value), "{value} in {printed}");
    }
}

fn with_authenticators(app: &mut App, types: Vec<AuthenticatorType>) {
    let mut me = app.session.user().expect("logged in").clone();
    me.mfa_enabled = !types.is_empty();
    me.authenticator_types = types;
    app.apply(CoreEvent::Gateway(fluxer_proto::GatewayEvent::UserUpdate(
        Box::new(me),
    )));
}

/// Passkeys as the only second factor (set up in the web app): "Backup codes" / "View codes"
/// is offered (`hasAnyMfa`, `SecurityTab.tsx:155, 376`), and deleting the last passkey warns
/// with the original's text (`SecurityTab.tsx:236, 254-270`), the other text when the
/// authenticator app is on too.
#[test]
fn passkey_second_factor_offers_backup_codes_and_warns_on_the_last() {
    let mut app = app();
    let mut state = State::default();
    on_account(&mut app);
    with_authenticators(&mut app, vec![AuthenticatorType::WebAuthn]);
    let model = security_model(&app);
    assert!(!model.totp_on && model.backup_codes);
    let page = texts(&app, &state);
    assert!(has(&page, security::BACKUP_CODES), "{page:?}");
    assert!(has(&page, security::VIEW_CODES), "{page:?}");

    // Two passkeys: no warning.
    let id = Private("EXAMPLE-CREDENTIAL-ID-1".to_owned());
    act(
        &mut app,
        &mut state,
        sec(security::Message::DeletePasskey(id.clone())),
    );
    let confirm = texts(&app, &state);
    assert!(has(&confirm, security::DELETE_PASSKEY), "{confirm:?}");
    assert!(!has(&confirm, security::LAST_PASSKEY_ONLY_FACTOR));
    assert!(!has(&confirm, security::LAST_PASSKEY_WITH_TOTP));
    act(
        &mut app,
        &mut state,
        sec(security::Message::CancelDeletePasskey),
    );

    // The last one, passkeys the only second factor.
    let mut one = passkeys();
    one.truncate(1);
    app.apply(CoreEvent::Api(ApiResult::Passkeys(one)));
    act(
        &mut app,
        &mut state,
        sec(security::Message::DeletePasskey(id.clone())),
    );
    let confirm = texts(&app, &state);
    assert!(
        has(
            &confirm,
            "Are you sure you want to delete the passkey Example security key?"
        ),
        "{confirm:?}"
    );
    assert!(
        has(
            &confirm,
            "This is your last passkey and passkeys are your second factor. Deleting it turns \
             off two-factor authentication for your account, and your current backup codes \
             will stop working."
        ),
        "{confirm:?}"
    );
    act(
        &mut app,
        &mut state,
        sec(security::Message::CancelDeletePasskey),
    );

    // With the authenticator app too.
    with_authenticators(
        &mut app,
        vec![AuthenticatorType::Totp, AuthenticatorType::WebAuthn],
    );
    act(
        &mut app,
        &mut state,
        sec(security::Message::DeletePasskey(id.clone())),
    );
    let confirm = texts(&app, &state);
    assert!(
        has(
            &confirm,
            "This is your last passkey. Once it's gone you won't be able to use a passkey as \
             your second factor."
        ),
        "{confirm:?}"
    );
    assert!(!has(&confirm, security::LAST_PASSKEY_ONLY_FACTOR));
    act(
        &mut app,
        &mut state,
        sec(security::Message::CancelDeletePasskey),
    );

    // Passkeys no second factor: the last one deletes without a warning, no backup codes.
    with_authenticators(&mut app, Vec::new());
    assert!(!security_model(&app).backup_codes);
    assert!(!has(&texts(&app, &state), security::VIEW_CODES));
    act(
        &mut app,
        &mut state,
        sec(security::Message::DeletePasskey(id)),
    );
    let confirm = texts(&app, &state);
    assert!(has(&confirm, security::DELETE_PASSKEY), "{confirm:?}");
    assert!(!has(&confirm, security::LAST_PASSKEY_ONLY_FACTOR));
    assert!(!has(&confirm, security::LAST_PASSKEY_WITH_TOTP));
}
