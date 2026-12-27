//! The updater's views (Text chat 73, update §6): the header's update button (the client
//! title bar's under that bar, #1500), the update
//! modals (restart in a call, error, manual download), Advanced → "Updates" and the settings
//! sidebar's client info footer. The store is driven with the updater's events as the
//! runtime sends them; the feed's answers are manifests parsed from `fixtures/update/`.
//! The tests that lay out or click a view use the software renderer.

use flaxative_core::selectors::{UpdateIcon, update_button, update_settings};
use flaxative_core::update::{
    BuildInfo, DownloadedFile, InstallCapability, ManualReason, UpdateAction, UpdateCommand,
    UpdateError, UpdateEvent, UpdateStatus,
};
use flaxative_core::voice::VoiceEvent;
use flaxative_core::{App, CoreEvent, Effect, SettingsTab, UserAction};
use flaxative_ui::screens::main::modals::update::{self as update_modal, ModalKind};
use flaxative_ui::screens::main::{self, update_button as button_view};
use flaxative_ui::screens::settings::{self, Message as SettingsMessage, Outcome, Panel, advanced};
use fluxer_proto::update::{Channel, Manifest, PlatformKey, ReleaseVersion, parse_manifest};
use url::Url;

mod common;
use common::{CHARLIE, HANGOUT, user, voice_state, voice_update};

const NIGHTLY: &[u8] = include_bytes!("../../../fixtures/update/nightly_v1.json");
/// The nightly fixture with a changelog (2026.1113.412: a highlight #1541, a fix #1540, an
/// other line; 2026.1112.400: a fix #1363).
const NIGHTLY_CHANGELOG: &[u8] = include_bytes!("../../../fixtures/update/nightly_changelog.json");
const FEED: &str = "https://git.forked.io/charles/fluxer-native/releases/download/update-feed/";
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

fn v(text: &str) -> ReleaseVersion {
    text.parse().expect("a release version")
}

fn nightly() -> Manifest {
    parse_manifest(
        NIGHTLY,
        &Url::parse(FEED).expect("feed URL"),
        Channel::Nightly,
    )
    .expect("the nightly fixture parses")
}

/// The fixture user logged in with #general open (`common::app_with_history`).
fn logged_in() -> App {
    common::app_with_history(Vec::new())
}

fn event(app: &mut App, event: UpdateEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Update(event))
}

fn act(app: &mut App, action: UpdateAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Update(action)))
}

fn commands(effects: &[Effect]) -> Vec<&UpdateCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Update(command) => Some(command),
            _ => None,
        })
        .collect()
}

/// A release build, 2026.1101.7 on nightly; `version: None` is a development build.
fn started(app: &mut App, version: Option<&str>, install: InstallCapability) {
    event(
        app,
        UpdateEvent::Started {
            build: BuildInfo {
                version: version.map(v),
                channel: Channel::Nightly,
                commit: "0123456789ab".to_owned(),
                platform: Some(PlatformKey::LinuxX86_64),
            },
            install,
            install_location: None,
            now_ms: 1_000,
        },
    );
}

/// Started with `install` and `automatic`, the first check answered with the nightly
/// fixture (2026.1113.412).
fn offered(app: &mut App, install: InstallCapability, automatic: bool) {
    started(app, Some("2026.1101.7"), install);
    act(app, UpdateAction::SetAutomatic(automatic));
    let id = app.machine.update.next_check.expect("a check is scheduled");
    app.apply(CoreEvent::Timer(id));
    event(
        app,
        UpdateEvent::Checked {
            channel: Channel::Nightly,
            result: Ok(Some(nightly())),
            now_ms: 20_000,
        },
    );
}

/// The nightly release offered with the button (automatic off).
fn available() -> App {
    let mut app = logged_in();
    offered(&mut app, InstallCapability::Restart, false);
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Available { .. }
    ));
    app
}

/// The button clicked on `available()`: a user-started download at 42 %.
fn downloading() -> App {
    let mut app = available();
    act(&mut app, UpdateAction::ButtonClicked);
    event(
        &mut app,
        UpdateEvent::Progress {
            received: 42,
            total: 100,
        },
    );
    app
}

/// The user-started download failed.
fn failed() -> App {
    let mut app = downloading();
    event(
        &mut app,
        UpdateEvent::Downloaded(Err(UpdateError::Download(
            "the connection dropped".to_owned(),
        ))),
    );
    app
}

fn downloaded_to(app: &mut App, location: &str) {
    event(
        app,
        UpdateEvent::Downloaded(Ok(DownloadedFile {
            version: v("2026.1113.412"),
            location_display: location.to_owned(),
        })),
    );
}

/// Connected to #Hangout with the update downloaded in the background and `Ready`.
fn ready_in_a_call() -> App {
    let mut app = logged_in();
    offered(&mut app, InstallCapability::Restart, true);
    downloaded_to(&mut app, "staging");
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(common::GUILD),
            channel_id: HANGOUT,
        },
    );
    app.apply(CoreEvent::Gateway(common::dispatch(VOICE_SERVER_UPDATE)));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    app
}

/// A manual install (`reason`) whose download to Downloads finished.
fn manually_downloaded(reason: ManualReason) -> App {
    let mut app = logged_in();
    offered(&mut app, InstallCapability::Manual(reason), true);
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(
        matches!(
            commands(&effects).as_slice(),
            [UpdateCommand::Download { .. }]
        ),
        "{effects:?}"
    );
    downloaded_to(&mut app, "~/Downloads/Flaxative-2026.1113.412.AppImage");
    app
}

/// The nightly release with its changelog offered to 2026.1101.7 with the button.
fn available_with_changelog() -> App {
    let mut app = logged_in();
    started(&mut app, Some("2026.1101.7"), InstallCapability::Restart);
    act(&mut app, UpdateAction::SetAutomatic(false));
    act(&mut app, UpdateAction::CheckNow);
    let manifest = parse_manifest(
        NIGHTLY_CHANGELOG,
        &Url::parse(FEED).expect("feed URL"),
        Channel::Nightly,
    )
    .expect("the changelog fixture parses");
    event(
        &mut app,
        UpdateEvent::Checked {
            channel: Channel::Nightly,
            result: Ok(Some(manifest)),
            now_ms: 20_000,
        },
    );
    app
}

#[test]
fn whats_new_is_in_the_updates_controls() {
    let mut app = available_with_changelog();
    let model = updates_panel(&mut app);
    let advanced::UpdatesContent::Controls(controls) = advanced::updates_content(&model) else {
        panic!("a release build has the controls");
    };
    let whats_new = controls.whats_new.expect("What's new");
    assert_eq!(whats_new.title, "What's new");
    // The toggles and issue numbers reach the store as update actions.
    for action in [
        UpdateAction::ShowAllChanges(true),
        UpdateAction::OpenIssue(1541),
    ] {
        assert_eq!(
            format!(
                "{:?}",
                settings_action(&app, SettingsMessage::Update(action))
            ),
            format!("{:?}", UserAction::Update(action))
        );
    }
    // Without a changelog: no section.
    let mut app = available();
    assert_eq!(updates_panel(&mut app).whats_new, None);
}

fn settings_action(app: &App, message: SettingsMessage) -> UserAction {
    match settings::update(message, app) {
        Outcome::Action(action) => action,
        other => panic!("expected an action, got {other:?}"),
    }
}

// --- the title bar's update button (#1500) ---------------------------------------------------

/// "Ready to restart": downloaded in the background and staged.
fn ready() -> App {
    let mut app = logged_in();
    offered(&mut app, InstallCapability::Restart, true);
    downloaded_to(&mut app, "staging");
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
    app
}

#[test]
fn the_title_bar_holds_the_button_whenever_the_header_would() {
    let local = flaxative_ui::Local::default();
    let bar = |app: &App| {
        flaxative_ui::app::bar_model(app, &local, "Flaxative", "")
            .update
            .map(|(model, _)| model)
    };
    // Available, downloading (spinning, disabled), failed (the error glyph), ready.
    for (state, app) in [
        ("available", available()),
        ("downloading", downloading()),
        ("failed", failed()),
        ("ready", ready()),
    ] {
        let header = update_button(&app);
        assert!(header.is_some(), "{state}");
        assert_eq!(bar(&app), header, "{state}");
    }
    assert_eq!(
        bar(&downloading()).map(|model| model.icon),
        Some(UpdateIcon::Spinning)
    );
    assert_eq!(
        bar(&failed()).map(|model| model.icon),
        Some(UpdateIcon::Error)
    );
    // None while there is nothing to offer.
    assert_eq!(bar(&logged_in()), None);
}

// --- the header button: models and messages -----------------------------------------------

#[test]
fn button_click_sends_button_clicked() {
    let app = available();
    let model = update_button(&app).expect("the button shows");
    assert_eq!(model.icon, UpdateIcon::Download);
    assert!(model.enabled);
    let actions = main::update(
        &mut flaxative_ui::Local::default(),
        main::Message::Update(UpdateAction::ButtonClicked),
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", [UserAction::Update(UpdateAction::ButtonClicked)])
    );
}

#[test]
fn tooltip_shows_progress_percent() {
    let app = downloading();
    let model = update_button(&app).expect("the button shows while downloading");
    assert_eq!(model.icon, UpdateIcon::Spinning);
    assert_eq!(model.tooltip, "Updating… 42%");
    assert!(button_view::spinning(&app), "the animation clock runs");
    assert!(!button_view::spinning(&available()));
}

#[test]
fn call_header_uses_white_icon() {
    let theme = flaxative_ui::theme::Theme::DARK;
    let model = update_button(&available()).expect("the button shows");
    let green = iced::Color::from_rgb8(0x22, 0xc5, 0x5e);
    assert_eq!(button_view::icon_color(&model, false, &theme), green);
    assert_eq!(
        button_view::icon_color(&model, true, &theme),
        iced::Color::WHITE
    );
    let error = update_button(&failed()).expect("the error affordance shows");
    assert_eq!(error.icon, UpdateIcon::Error);
    assert_eq!(
        button_view::icon_color(&error, false, &theme),
        theme.colors().status_danger
    );
}

// --- the modals ---------------------------------------------------------------------------

#[test]
fn error_icon_opens_error_modal() {
    let mut app = failed();
    assert!(update_modal::model(&app).is_none(), "closed until clicked");
    act(&mut app, UpdateAction::ButtonClicked);
    let modal = update_modal::model(&app).expect("the error modal opens");
    assert_eq!(modal.kind, ModalKind::Error);
    assert_eq!(modal.title, "Couldn't download the update");
    let buttons: Vec<(&str, UpdateAction)> = modal
        .buttons
        .iter()
        .map(|button| (button.label.as_str(), button.action))
        .collect();
    assert_eq!(
        buttons,
        [
            ("Download manually", UpdateAction::OpenNotes),
            ("Try again", UpdateAction::ButtonClicked),
        ]
    );
    assert_eq!(modal.close, UpdateAction::DismissError);
    // "Try again" downloads again.
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(
        matches!(
            commands(&effects).as_slice(),
            [UpdateCommand::Download { .. }]
        ),
        "{effects:?}"
    );
    assert!(update_modal::model(&app).is_none());
}

#[test]
fn confirm_restart_modal_buttons() {
    let mut app = ready_in_a_call();
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(commands(&effects).is_empty(), "never restarts in a call");
    let modal = update_modal::model(&app).expect("the confirmation opens");
    assert_eq!(modal.kind, ModalKind::ConfirmRestart);
    assert_eq!(modal.title, "Restart to update?");
    assert!(
        modal
            .text
            .contains("Aurora restarts on 2026.1113.412 and puts you back in Hangout."),
        "{modal:?}"
    );
    let buttons: Vec<(&str, UpdateAction)> = modal
        .buttons
        .iter()
        .map(|button| (button.label.as_str(), button.action))
        .collect();
    assert_eq!(
        buttons,
        [
            ("Later", UpdateAction::CancelRestart),
            ("Restart", UpdateAction::ConfirmRestart),
        ]
    );
    assert_eq!(modal.close, UpdateAction::CancelRestart);
    // "Restart" checks the feed once more before installing (#740).
    let effects = act(&mut app, UpdateAction::ConfirmRestart);
    assert!(
        matches!(
            commands(&effects).as_slice(),
            [UpdateCommand::Check {
                channel: Channel::Nightly
            }]
        ),
        "{effects:?}"
    );
    assert!(update_modal::model(&app).is_none());
}

#[test]
fn confirm_restart_modal_says_a_screen_share_does_not_come_back() {
    // #784: the restart joins the call again, never the share (the picker and the user's
    // consent are needed again). Not sharing: not a word about it.
    let mut app = ready_in_a_call();
    act(&mut app, UpdateAction::ButtonClicked);
    let modal = update_modal::model(&app).expect("the confirmation opens");
    assert!(!modal.text.contains("screen share"), "{modal:?}");
    act(&mut app, UpdateAction::CancelRestart);

    let mut sharing = voice_state(CHARLIE, "amber-kestrel");
    sharing["self_stream"] = serde_json::Value::Bool(true);
    voice_update(&mut app, sharing);
    act(&mut app, UpdateAction::ButtonClicked);
    let modal = update_modal::model(&app).expect("the confirmation opens");
    assert_eq!(
        modal.text,
        "Aurora restarts on 2026.1113.412 and puts you back in Hangout.\n\n\
         Your screen share stops and does not come back by itself: share again after the \
         restart."
    );
}

#[test]
fn confirm_restart_modal_names_the_newer_release_downloading() {
    // #740: A is ready, B downloads in the background to replace it; the click in a call
    // still asks, and names B, the version that will be installed.
    let mut app = ready_in_a_call();
    let id = app.machine.update.next_check.expect("a check is scheduled");
    app.apply(CoreEvent::Timer(id));
    let mut newer = nightly();
    newer.version = v("2026.1114.3");
    event(
        &mut app,
        UpdateEvent::Checked {
            channel: Channel::Nightly,
            result: Ok(Some(newer)),
            now_ms: 30_000,
        },
    );
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Downloading { .. }
    ));
    assert!(update_button(&app).is_some(), "the button stays");
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(commands(&effects).is_empty(), "never restarts in a call");
    let modal = update_modal::model(&app).expect("the confirmation opens");
    assert_eq!(modal.kind, ModalKind::ConfirmRestart);
    assert!(
        modal
            .text
            .contains("Aurora restarts on 2026.1114.3 and puts you back in Hangout."),
        "{modal:?}"
    );
}

#[test]
fn manual_download_modal_shows_path_and_show_in_folder() {
    let mut app = manually_downloaded(ManualReason::ReadOnlyLocation);
    let modal = update_modal::model(&app).expect("the manual download modal opens");
    assert_eq!(modal.kind, ModalKind::Downloaded);
    assert_eq!(modal.title, "Aurora 2026.1113.412 is downloaded");
    assert_eq!(
        modal.path.as_deref(),
        Some("~/Downloads/Flaxative-2026.1113.412.AppImage")
    );
    let buttons: Vec<(&str, UpdateAction)> = modal
        .buttons
        .iter()
        .map(|button| (button.label.as_str(), button.action))
        .collect();
    assert_eq!(
        buttons,
        [
            ("What's new", UpdateAction::OpenNotes),
            ("Show in folder", UpdateAction::RevealDownload),
        ]
    );
    let effects = act(&mut app, UpdateAction::RevealDownload);
    assert!(
        matches!(
            commands(&effects).as_slice(),
            [UpdateCommand::RevealDownload]
        ),
        "{effects:?}"
    );
    act(&mut app, modal.close);
    assert!(update_modal::model(&app).is_none());
}

#[test]
fn package_format_changed_modal_says_run_the_installer_once() {
    let app = manually_downloaded(ManualReason::PackageFormatChanged);
    let modal = update_modal::model(&app).expect("the manual download modal opens");
    assert!(
        modal
            .text
            .contains("Run the installer once to install Aurora; after that it updates itself."),
        "{modal:?}"
    );
    assert!(
        modal
            .buttons
            .iter()
            .any(|button| button.action == UpdateAction::RevealDownload)
    );
}

// --- Advanced → Updates -------------------------------------------------------------------

fn updates_panel(app: &mut App) -> flaxative_core::selectors::UpdateSettingsModel {
    user(
        app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Updates(model) => Some(model),
            _ => None,
        })
        .expect("the Advanced tab has the Updates section")
}

#[test]
fn updates_section_controls_send_actions() {
    let mut app = logged_in();
    started(&mut app, Some("2026.1101.7"), InstallCapability::Restart);
    let model = updates_panel(&mut app);
    assert_eq!(model, update_settings(&app));
    let advanced::UpdatesContent::Controls(controls) = advanced::updates_content(&model) else {
        panic!("a release build has the controls");
    };
    assert_eq!(
        controls.version_line,
        "Current version 2026.1101.7 (Nightly)"
    );
    assert!(controls.check_enabled);
    for action in [
        UpdateAction::CheckNow,
        UpdateAction::SetChannel(Channel::Stable),
        UpdateAction::SetAutomatic(false),
    ] {
        assert_eq!(
            format!(
                "{:?}",
                settings_action(&app, SettingsMessage::Update(action))
            ),
            format!("{:?}", UserAction::Update(action))
        );
    }
    // The channel choices: nightly, then stable.
    let channels: Vec<Channel> = controls.channels.iter().map(|c| c.value).collect();
    assert_eq!(channels, [Channel::Nightly, Channel::Stable]);
    assert_eq!(
        controls.channel_description,
        "Every build that passes CI. Changes often and may break."
    );
}

#[test]
fn install_on_quit_switch_is_on_by_default_and_sends_set_automatic() {
    let mut app = logged_in();
    started(&mut app, Some("2026.1101.7"), InstallCapability::Restart);
    let model = updates_panel(&mut app);
    let advanced::UpdatesContent::Controls(controls) = advanced::updates_content(&model) else {
        panic!("a release build has the controls");
    };
    assert!(controls.automatic, "on by default");
    assert_eq!(
        advanced::INSTALL_ON_QUIT,
        "Install updates automatically when quitting"
    );
    assert!(
        controls
            .automatic_help
            .starts_with("Updates download in the background and install when you quit Aurora."),
        "{controls:?}"
    );
    let action = settings_action(
        &app,
        SettingsMessage::Update(UpdateAction::SetAutomatic(false)),
    );
    app.apply(CoreEvent::User(action));
    assert!(!app.machine.update.settings_view.automatic);
    let model = updates_panel(&mut app);
    let advanced::UpdatesContent::Controls(controls) = advanced::updates_content(&model) else {
        panic!("a release build has the controls");
    };
    assert!(!controls.automatic);
}

#[test]
fn stable_option_disabled_when_unpublished() {
    let mut app = logged_in();
    started(&mut app, Some("2026.1101.7"), InstallCapability::Restart);
    std::sync::Arc::make_mut(&mut app.machine)
        .update
        .stable_published = Some(false);
    let model = updates_panel(&mut app);
    let advanced::UpdatesContent::Controls(controls) = advanced::updates_content(&model) else {
        panic!("a release build has the controls");
    };
    let stable = &controls.channels[1];
    assert_eq!(stable.value, Channel::Stable);
    assert!(stable.disabled);
    assert!(stable.label.contains("No stable release yet"), "{stable:?}");
    // Picking it does nothing.
    assert!(matches!(
        settings::update(
            SettingsMessage::Update(UpdateAction::SetChannel(Channel::Stable)),
            &app
        ),
        Outcome::None
    ));
    // Published (or not known yet), it can be picked.
    std::sync::Arc::make_mut(&mut app.machine)
        .update
        .stable_published = Some(true);
    let model = updates_panel(&mut app);
    let advanced::UpdatesContent::Controls(controls) = advanced::updates_content(&model) else {
        panic!("a release build has the controls");
    };
    assert!(!controls.channels[1].disabled);
    assert_eq!(controls.channels[1].label, "Stable");
}

#[test]
fn dev_build_shows_only_the_notice() {
    let mut app = logged_in();
    started(&mut app, None, InstallCapability::Restart);
    let model = updates_panel(&mut app);
    assert_eq!(
        advanced::updates_content(&model),
        advanced::UpdatesContent::DevelopmentBuild(
            "This is a development build. It does not update itself."
        )
    );
}

/// #614: where the app is installed, from `Started`; "Open folder" asks the store, in a
/// development build too.
const INSTALL_DIR: &str = r"C:\Users\ada\AppData\Local\Flaxative\current";

fn started_in(app: &mut App, version: Option<&str>, location: &str) {
    event(
        app,
        UpdateEvent::Started {
            build: BuildInfo {
                version: version.map(v),
                channel: Channel::Nightly,
                commit: "0123456789ab".to_owned(),
                platform: Some(PlatformKey::LinuxX86_64),
            },
            install: InstallCapability::Restart,
            install_location: Some(location.to_owned()),
            now_ms: 1_000,
        },
    );
}

#[test]
fn install_location_is_in_the_updates_section_and_opens_the_folder() {
    for version in [Some("2026.1101.7"), None] {
        let mut app = logged_in();
        started_in(&mut app, version, INSTALL_DIR);
        let model = updates_panel(&mut app);
        assert_eq!(model.install_location.as_deref(), Some(INSTALL_DIR));
        let action = settings_action(
            &app,
            SettingsMessage::Update(UpdateAction::OpenInstallLocation),
        );
        assert_eq!(
            format!("{action:?}"),
            format!(
                "{:?}",
                UserAction::Update(UpdateAction::OpenInstallLocation)
            )
        );
        let effects = app.apply(CoreEvent::User(action));
        assert_eq!(
            commands(&effects),
            [&UpdateCommand::OpenInstallLocation],
            "{version:?}"
        );
    }
}

// --- the client info footer -----------------------------------------------------------------

#[test]
fn client_info_click_copies_build_info() {
    use flaxative_ui::screens::settings::client_info;

    let mut app = logged_in();
    assert_eq!(
        client_info::model(&app),
        None,
        "nothing to say before Started"
    );
    started(&mut app, Some("2026.1113.412"), InstallCapability::Restart);
    let line = client_info::model(&app).expect("the footer shows");
    assert!(
        line.starts_with("Nightly Aurora 2026.1113.412 (0123456789ab)\n"),
        "{line:?}"
    );
    let mut state = settings::State::default();
    let message = SettingsMessage::CopyClientInfo;
    settings::apply_local(&mut state, &message);
    assert!(state.client_info_copied, "the footer says Copied");
    match settings::update(message, &app) {
        Outcome::Copy(text) => assert_eq!(text, line),
        other => panic!("expected a copy, got {other:?}"),
    }
    // Leaving the tab forgets it.
    settings::apply_local(
        &mut state,
        &SettingsMessage::SelectTab(SettingsTab::Appearance),
    );
    assert!(!state.client_info_copied);
}

// --- laid out and clicked (software renderer) -----------------------------------------------

mod headless;

mod rendered {
    use iced::{Point, mouse};

    use super::headless::Harness;
    use super::*;
    use flaxative_ui::UiMessage;
    use flaxative_ui::theme::DARK;

    /// The header's padding, tool width and gap (`ChannelHeader.module.css`).
    const EDGE: f32 = 16.0;
    const TOOL: f32 = 32.0;
    const GAP: f32 = 16.0;

    /// The centre of the header tool `n` places from the right (0: the inbox).
    fn tool(n: f32) -> Point {
        tool_at(super::headless::SIZE, n, 12.0)
    }

    fn tool_at(size: iced::Size, n: f32, gap: f32) -> Point {
        Point::new(
            size.width - EDGE - TOOL / 2.0 - n * (TOOL + gap),
            DARK.layout.header_height / 2.0,
        )
    }

    fn click_main(app: &App, at: Point) -> Vec<String> {
        click_main_at(app, super::headless::SIZE, at)
    }

    fn click_main_at(app: &App, size: iced::Size, at: Point) -> Vec<String> {
        let local = flaxative_ui::Local::default();
        let mut harness = Harness::sized(size);
        let mut frame = harness.frame(flaxative_ui::view(app, &local));
        harness
            .click(&mut frame, at, mouse::Button::Left)
            .into_iter()
            .map(|message| format!("{message:?}"))
            .collect()
    }

    fn update_clicked() -> String {
        format!(
            "{:?}",
            UiMessage::Main(main::Message::Update(UpdateAction::ButtonClicked))
        )
    }

    /// The Updates section shows the version, then the install location's label, folder and
    /// "Open folder", which sends `OpenInstallLocation`; without a location there is none.
    #[test]
    fn install_location_row_is_drawn_and_its_button_clicks() {
        let mut app = logged_in();
        started_in(&mut app, Some("2026.1101.7"), INSTALL_DIR);
        let model = update_settings(&app);
        let mut harness = Harness::new();
        let mut frame = harness.frame(advanced::updates_view(&model));
        let placed = harness.placed(&mut frame);
        let at = |label: &str| {
            placed
                .iter()
                .find(|(text, _)| text == label)
                .unwrap_or_else(|| panic!("{label:?} in {placed:?}"))
                .1
        };
        let version = at("Current version 2026.1101.7 (Nightly)");
        let label = at(advanced::INSTALL_LOCATION);
        let folder = at(INSTALL_DIR);
        let open = at(advanced::OPEN_FOLDER);
        assert!(version.y < label.y && label.y < folder.y, "{placed:?}");
        assert!(
            open.x > folder.x + folder.width,
            "the button is beside the folder"
        );
        let mut frame = harness.frame(advanced::updates_view(&model));
        let messages: Vec<String> = harness
            .click(&mut frame, open.center(), mouse::Button::Left)
            .into_iter()
            .map(|message| format!("{message:?}"))
            .collect();
        assert_eq!(
            messages,
            [format!(
                "{:?}",
                SettingsMessage::Update(UpdateAction::OpenInstallLocation)
            )]
        );

        // Before the runtime said where the app is: no row.
        let mut app = logged_in();
        started(&mut app, Some("2026.1101.7"), InstallCapability::Restart);
        let model = update_settings(&app);
        let mut frame = harness.frame(advanced::updates_view(&model));
        let texts = harness.texts(&mut frame);
        assert!(
            !texts.iter().any(|t| t == advanced::OPEN_FOLDER),
            "{texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t == advanced::INSTALL_LOCATION),
            "{texts:?}"
        );
    }

    #[test]
    fn no_button_when_model_is_none() {
        let app = logged_in();
        assert_eq!(update_button(&app), None);
        // Where it would be, the search bar's end is; nothing asks for an update.
        let published = click_main(&app, tool(1.0));
        assert!(!published.contains(&update_clicked()), "{published:?}");
    }

    #[test]
    fn button_sits_before_the_existing_header_tools() {
        let app = available();
        // `ChannelHeader.tsx:1152`: the search bar, the update button, the inbox.
        let inbox = format!("{:?}", UiMessage::Main(main::Message::ToggleInbox));
        // At minimum and normal compact widths, the two tools are still adjacent
        // and reachable; wide layouts retain their original spacing.
        for (size, gap) in [
            (iced::Size::new(800.0, 600.0), 12.0),
            (super::headless::SIZE, 12.0),
            (iced::Size::new(1280.0, 720.0), GAP),
        ] {
            assert_eq!(click_main_at(&app, size, tool_at(size, 1.0, gap)), [update_clicked()], "{size:?}");
            assert_eq!(click_main_at(&app, size, tool_at(size, 0.0, gap)), [inbox.clone()], "{size:?}");
        }
    }

    /// Under the client's title bar the header has neither the update button nor the inbox:
    /// they are the bar's; the bar's update button clicks as the header's did, and is inert
    /// while it spins.
    #[test]
    fn under_the_client_bar_the_button_is_the_bars() {
        use flaxative_ui::widgets::title_bar::{self, Bar, Chrome};
        let app = available();
        flaxative_ui::widgets::title_bar::set_bar_drawn(true);
        let published = click_main(&app, tool(1.0));
        assert!(!published.contains(&update_clicked()), "{published:?}");
        let published = click_main(&app, tool(0.0));
        let inbox = format!("{:?}", UiMessage::Main(main::Message::ToggleInbox));
        assert!(!published.contains(&inbox), "{published:?}");
        flaxative_ui::widgets::title_bar::set_bar_drawn(false);
        // As the header had it: the update button, then the inbox.
        assert_eq!(click_main(&app, tool(1.0)), [update_clicked()]);

        let width = super::headless::SIZE.width;
        let update_at = Point::new(width - title_bar::inbox_right() - 32.0 - 4.0 - 16.0, 16.0);
        let chrome = Chrome {
            system_title_bar: false,
            maximized: false,
            fullscreen: false,
            transparent: false,
            zoom: 100,
        };
        let click_bar = |app: &App| {
            let local = flaxative_ui::Local::default();
            let bar = Bar::plain(flaxative_ui::app::bar_model(app, &local, "Flaxative", ""));
            let view = title_bar::chrome(
                iced::widget::space().into(),
                chrome,
                bar,
                UiMessage::TitleBar,
            );
            let mut harness = Harness::new();
            let mut frame = harness.frame(view);
            harness
                .click(&mut frame, update_at, mouse::Button::Left)
                .into_iter()
                .map(|message| format!("{message:?}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            click_bar(&app),
            [format!(
                "{:?}",
                UiMessage::TitleBar(title_bar::Message::Update)
            )]
        );
        assert_eq!(
            click_bar(&failed()),
            [format!(
                "{:?}",
                UiMessage::TitleBar(title_bar::Message::Update)
            )]
        );
        assert!(click_bar(&downloading()).is_empty(), "inert while it spins");
    }

    #[test]
    fn button_disabled_while_spinning() {
        let app = downloading();
        let model = update_button(&app).expect("the button shows");
        assert!(!model.enabled);
        assert!(click_main(&app, tool(1.0)).is_empty());
        let mut harness = Harness::new();
        let mut frame = harness.frame(button_view::view(&model, false));
        assert!(
            harness
                .click(&mut frame, Point::new(16.0, 16.0), mouse::Button::Left)
                .is_empty()
        );
    }

    /// "What's new" under "Check for updates": the title, the highlight folded, "Show all
    /// changes"; a click on it unfolds; a click on "#1541" opens exactly
    /// https://git.forked.io/charles/fluxer-native/issues/1541.
    #[test]
    fn whats_new_folds_unfolds_and_opens_issue_links() {
        let mut app = available_with_changelog();
        let mut harness = Harness::new();
        let placed_of = |harness: &mut Harness, app: &App| {
            let mut frame = harness.frame(advanced::updates_view(&update_settings(app)));
            harness.placed(&mut frame)
        };
        let at = |placed: &[(String, iced::Rectangle)], label: &str| {
            placed
                .iter()
                .find(|(text, _)| text == label)
                .unwrap_or_else(|| panic!("{label:?} in {placed:?}"))
                .1
        };
        let placed = placed_of(&mut harness, &app);
        let check = at(&placed, advanced::CHECK_FOR_UPDATES);
        let title = at(&placed, "What's new");
        let highlight = at(&placed, "Community banners per community");
        let issue = at(&placed, "#1541");
        let toggle = at(&placed, flaxative_core::selectors::SHOW_ALL_CHANGES);
        assert!(check.y < title.y && title.y < highlight.y && highlight.y < toggle.y);
        assert!(issue.x > highlight.x, "the issue number ends the line");
        assert!(
            !placed.iter().any(|(text, _)| text == "A new tray icon"),
            "folded to the highlights: {placed:?}"
        );

        // "#1541" opens the issue page, built from the number.
        let mut frame = harness.frame(advanced::updates_view(&update_settings(&app)));
        let messages = harness.click(&mut frame, issue.center(), mouse::Button::Left);
        let [message] = messages.as_slice() else {
            panic!("one message: {messages:?}");
        };
        let action = settings_action(&app, message.clone());
        assert_eq!(
            format!("{action:?}"),
            format!("{:?}", UserAction::Update(UpdateAction::OpenIssue(1541)))
        );
        let effects = app.apply(CoreEvent::User(action));
        assert!(
            matches!(effects.as_slice(), [Effect::OpenUrl(url)]
                if url.as_str() == "https://git.forked.io/charles/fluxer-native/issues/1541"),
            "{effects:?}"
        );

        // "Show all changes" unfolds; "Show fewer changes" folds again.
        let mut frame = harness.frame(advanced::updates_view(&update_settings(&app)));
        let messages = harness.click(&mut frame, toggle.center(), mouse::Button::Left);
        let [message] = messages.as_slice() else {
            panic!("one message: {messages:?}");
        };
        let action = settings_action(&app, message.clone());
        app.apply(CoreEvent::User(action));
        let placed = placed_of(&mut harness, &app);
        for line in [
            "Voice moves keep the connection",
            "Mixed-direction text renders",
            "A new tray icon",
            "#1363",
            flaxative_core::selectors::SHOW_FEWER_CHANGES,
        ] {
            at(&placed, line);
        }
    }

    /// Up to date: "What's new in <version>" is a button that opens the version's lines.
    #[test]
    fn up_to_date_expander_opens_the_installed_versions_lines() {
        let mut app = logged_in();
        started(&mut app, Some("2026.1113.412"), InstallCapability::Restart);
        act(&mut app, UpdateAction::CheckNow);
        let manifest = parse_manifest(
            NIGHTLY_CHANGELOG,
            &Url::parse(FEED).expect("feed URL"),
            Channel::Nightly,
        )
        .unwrap();
        event(
            &mut app,
            UpdateEvent::Checked {
                channel: Channel::Nightly,
                result: Ok(Some(manifest)),
                now_ms: 20_000,
            },
        );
        let mut harness = Harness::new();
        let mut frame = harness.frame(advanced::updates_view(&update_settings(&app)));
        let placed = harness.placed(&mut frame);
        let (_, expander) = placed
            .iter()
            .find(|(text, _)| text == "What's new in 2026.1113.412")
            .unwrap_or_else(|| panic!("{placed:?}"))
            .clone();
        assert!(!placed.iter().any(|(text, _)| text == "A new tray icon"));
        let mut frame = harness.frame(advanced::updates_view(&update_settings(&app)));
        let messages = harness.click(&mut frame, expander.center(), mouse::Button::Left);
        let [message] = messages.as_slice() else {
            panic!("one message: {messages:?}");
        };
        let action = settings_action(&app, message.clone());
        app.apply(CoreEvent::User(action));
        let mut frame = harness.frame(advanced::updates_view(&update_settings(&app)));
        let texts = harness.texts(&mut frame);
        assert!(texts.iter().any(|t| t == "A new tray icon"), "{texts:?}");
    }

    /// A changelog word longer than the line (a URL, a hash) breaks where the line ends: the
    /// line grows taller, and the issue number stays in the window.
    #[test]
    fn a_long_word_in_a_changelog_line_wraps() {
        use flaxative_core::selectors::{ChangeLine, WhatsNew};
        let long = "x".repeat(400);
        let model = WhatsNew {
            title: "What's new".to_owned(),
            expander: false,
            expanded: true,
            lines: vec![ChangeLine {
                text: long.clone(),
                issue: Some(1541),
                highlight: false,
            }],
            toggle: None,
        };
        let mut harness = Harness::new();
        let mut frame = harness.frame(advanced::whats_new_view(&model));
        let placed = harness.placed(&mut frame);
        let at = |label: &str| {
            placed
                .iter()
                .find(|(text, _)| text == label)
                .unwrap_or_else(|| panic!("{label:?} in {placed:?}"))
                .1
        };
        let line = at(&long);
        let issue = at("#1541");
        let width = super::headless::SIZE.width;
        assert!(
            line.height > 3.0 * 20.0,
            "the word breaks over lines: {line:?}"
        );
        assert!(line.x + line.width <= width, "{line:?}");
        assert!(issue.x + issue.width <= width, "{issue:?}");
    }
}
